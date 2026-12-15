# Design

How jot looks and speaks, and why. What has worked, kept for the next
thing built.

## The one rule

**Quiet chrome, one hue that means something.** The terminal is the
content; everything around it steps back. Color is spent on one thing at a
time, and the reader always knows what it means.

## Color

- **Surfaces come from the theme**, mixed from its background and text
  (`Theme::chrome()`): `panel`, `side`, `edge`, `field`, `hover`, and three
  weights of text, `text`, `dim`, `faint`. No surface has a color of its
  own; a new theme recolors everything.
- **The accent is for what you pick**: the menu row under the pointer, the
  one filled button. A switch, on or off, a field and a list are neutral.
  Never for where you are.
- **Where you are is neutral**: a lighter step behind a row or a caption, a
  thin light ring with a gap around a dot or a picture. Focus never tints.
- **The workspace's color is the one hue that identifies.** It lives on
  its square, its dot, the foot bar; nowhere else. jot itself has
  one too, its red (`#E54D2E`), for the quake window's square.
  A project is gray: its badge, its mark in the sidebar, its mark and
  name only, so one thing never wears two colors. It wears a color only
  when given one by hand (Settings › Workspaces, or a pane's badge menu).
- **No status colors.** No green for done, red for failed, blue for
  running, amber for news. They read as another workspace's color, and
  most of the time say "fine". State, when it has to be shown, is a word
  or a glyph (`✓`, `0:42`).
- **Text on color picks dark or light by contrast** (WCAG), never by a
  brightness guess: cyan, teal and amber get dark text, violet and indigo
  light.

## Shape and size

- **One line a thing.** Rows are 26 px, captions 30, the foot bar 24. Never
  a two-line list item; a second fact goes dim at the right of the same
  line.
- **Small icons, tucked away.** Solar's linear set at a 2.25 line, 12 to
  13 px in a 24 to 28 px button. At rest the glyph alone; under the pointer
  a quiet lift (white at about 6 to 12%); chosen, the accent. No circles,
  no outlines.
- **Hairlines, not boxes.** Groups part by a 1 px `edge` line or space;
  cards only where a thing is picked from several (theme cards, formats).
- **Panels float** (`Canvas::panel`): radius 8, a 1 px edge, a soft shadow,
  a faint light along the top. Menus, tooltips, the palette, toasts.
- **Draw it right.** Dots are true circles (`Canvas::disc`), images are
  averaged down, never sampled; text is compared against VS Code at 4× before
  a font or blend change ships.

## Type

- **Geist** for the interface, **Fira Code** in the terminal. One UI size
  (13 px) with a small one for counts and keys; hierarchy comes from
  `text` / `dim` / `faint`, not from sizes. The terminal's text: Ctrl = and
  Ctrl − the window's, every pane's; Ctrl Shift = and Ctrl Shift − the pane
  you are in alone, in steps over the window's (so it keeps its lead as
  the window's changes), "+2" in its header (a click, or Ctrl Shift 0,
  gives it the window's again), kept with its own look (textsize.rs).
- **Settings** (settings.rs, settings_page.rs; the "jot: Settings" canvas):
  seven pages and a field that finds a setting in any of them. One line a
  setting: a plain name of a word or three, its control at the right, no
  sentence under it; two or three choices in view, more in a list. Group
  names small and dim. A small arrow only on what was changed. A list's row
  opens where it is. What needs more words has them under the pointer.
  Groups inside lists: small capitals, faint.

## Parts

- **The title bar** (P5a on the "jot: refresh, with Rex" canvas): the
  sidebar's button, then the machine as a chip (its icon, its name, a
  chevron: its panel, below), Go to anything (Ctrl K) as its icon, a line,
  and the machine's
  workspaces as tabs: each its mark in Glass, no square under it (its color a shade
  lighter at the top to a shade darker at the foot, a sheen across the top
  half, a soft shadow), its name, and on the one you are in its Alt key;
  one not as saved a dot after its name. + after them. Short of room, the
  tabs you are not in keep only their marks. A tab is clicked to go there,
  clicked twice to rename it in place, right-clicked for its menu, dragged
  to move it among the others (it follows the pointer, over the tabs, which
  move aside as its edge passes their middle; every window and the session keep the
  order). The tab you are in has its × always, the others with the
  pointer on them, over the end of the name, while the machine has another
  workspace: a click closes it at once, its terminals running on. A new tab
  grows from nothing where the + was, the others narrowing as it does; one
  closed narrows away, the + sliding with them (180 ms on FADE: a whole row
  on SNAP is too much). While the pointer is on the bar, what you click
  stays under it: close a tab and the next one's × comes there, after the
  last the rest widen so the × of the one before it does; add one where the
  tabs must narrow and the + does not move. Off the bar, they go back to
  equal shares. The
  window's buttons at the right. `workspace-tabs = false` puts the
  workspaces back at the sidebar's top; with the desktop's title bar they
  are there anyway.
- **Activity**: what the programs say of themselves. A program that rings
  (BEL) or sends a desktop notice (OSC 9, OSC 777: Claude Code's notices)
  while you are not in its pane waits on you; one that speaks Rex's
  program status (OSC 7501) says working, done, waiting or failed, and
  why. A tab whose workspace has a pane waiting has a ring at its right.
  Being in the
  pane puts away what it said, but for working. (The title bar had a bell
  with a list of them; it went, unused: the sidebar's Needs you, the tab's
  ring and Ctrl K's Waiting say the same.)
- **jot's own panels** (panel.rs, the "Side panels" boards): at the title
  bar's right, before the window's buttons and a line, four buttons: the
  roamer, Notes, Clipboard, To-do. The last three open a panel at the
  window's right, over every workspace, the panes and the roamer making
  room as for the sidebar; one at a time, the same button puts it away, its
  inner edge is dragged (never more than half the room). Which is up and how
  wide is every window's and browser tab's (state/panel.toml). A dot on the
  roamer's button while it is put away: amber, something in it waits on you;
  red, failed; green, done.
- **Whose a note or a to-do is** (tools/scope.rs): there is one list of
  each, and each thing in it is a pane's or global. A pane's Tools shows its
  own and what is added there is its; jot's panel shows all, the global ones
  first, then each pane's under its name, and what is added there is global.
  The chip in To-do's field (Tab) has it otherwise once; the chip on a row,
  under the pointer, says whose it is and is the menu that changes it. A
  pane is its terminal: shown in no pane it keeps what is its, ended, that
  is global; after a reboot what is brought back under another name is
  followed (an entry says which run of the session its name is of).
- **To-do** (tools/todo.rs): a tick, a line through it, under the rest until
  Clear done. A row clicked is changed in place; dragged, put elsewhere,
  under another pane's name that pane's. Start opens a Claude beside (its
  pane, or the one you are in), the words its prompt; its mark is on the row
  while it works (a click goes there), amber when it waits on you, and once
  it is at its prompt again (✳ in its title) the row asks "Done?".
- **The foot bar** (off by default since the workspaces are tabs in the
  title bar; `project-bar = true` brings it): the workspace's square with its number (one day an
  icon you choose), its name, the folder of the pane you are in (dim), a dot
  for each of the machine's workspaces (the one you are in ringed), and at
  the right the machine as a button and the clock. One machine's set at a
  time.
- **The sidebar**: with the workspaces as tabs, one view of every terminal
  ("my pick" on the Terminals boards of the "jot: not built yet" canvas;
  src/app/sidelist.rs), so that thirty of them read: a field to find one
  (by its name, its folder or its workspace; the arrows, Enter goes, Esc);
  Needs you, those waiting on you, there only while there are any; then a
  row for each workspace in the tabs' order, the one you are in open,
  another opened by a click, its terminals' marks at its right while
  folded (an agent's bright, a shell's dim); then Not in a window, folded,
  the same shells one row, Close N idle shells (asked first). A terminal is
  named by what it is on: its given name, else its program's title without
  the machine, the folder and the project in front, else the program
  ("Claude 1", "Claude 2"), else "shell"; its folder dim where it is not
  its workspace's. A click goes to it where it is; one in no window opens
  beside the pane you are in; Ctrl click, beside, either. Without the tabs,
  the workspaces first (the machine the foot bar shows),
  a row each: its mark on its color, its name, its folder dim, its Alt key
  at the right; the one you are in a neutral step lighter. Under a line,
  the terminals machine by machine, each its project's mark and name, the
  rest of its name dim, its number at the right. The two scroll each on
  its own; the workspaces take what they need up to two fifths, and the
  line between is dragged to give them more or less; with the pointer over
  the sidebar each shows a thin rounded scrollbar at its right edge, its
  thumb dragged (a press on its track brings it there). Each scrolls by
  the pixel, as any list; a row only partly in view at either edge is
  drawn cut there, never left out. A terminal's card shows beside its row only once
  the pointer rests there, not as it passes.
- **Workspaces are saved as you build them; a look is not.** A split, a
  pane closed, Alt N, a terminal dragged onto a pane: saved at once. A
  terminal put in a pane to look at it (a sidebar click, Alt , and Alt .,
  Alt ') is a peek: a quiet KEEP tag on its caption, a dot after the
  workspace's name, Revert and Save in its row. Typed into, KEEP clicked
  or Save, it is kept. A peek stays while jot runs (leave and come back,
  it is there); a restart opens the workspace as saved. Ctrl Shift Z
  undoes the last layout change saved. Its name and look are not part of
  it: they change at once.
- **A link's or path's card** (the "jot: link hover" canvas): the pointer
  on a URL, an address a server printed (192.168.1.20:8080,
  localhost:5173, [::1]:8080: opened over http), a file or a folder puts
  a chip (the text color, faint) behind
  it at once and shows the hand. One click copies it (the URL, the path
  with its line, the hash as it reads), its strip's Copy saying ✓ Copied a
  moment; a double click or a Ctrl click opens it (the "jot: link
  affordance" canvas, D); a drag from it carries it (below). In a program
  that takes the mouse (Claude Code, vim) too: a click on a link is the
  link's, the rest of the pane the program's. Rested there 0.6 s, a strip
  of buttons right over the pointer ("B" on the "jot: link card rework"
  canvas; placed as its "B, placed" board: its first button over where
  the pointer was, above the link's first row, under its last with no
  room above; only the window's edges slide it; what is on it H5 on the
  "jot: not built yet" canvas), each an icon and a word, a line between:
  Copy always, first; a ⌄ with the other ways to copy it (the menu's Copy
  as ›); Insert (at the prompt); Open (its tooltip where: Open in browser,
  at line N, in jog); Peek for a file, a folder, a picture or a video; and
  a ⋮ with its whole menu. Either's menu hangs from its button, which stays
  lit, the strip staying with it (over it with no room under); another
  button clicked does its own thing, the same one shuts the menu. A folder has cd here and In a pane for Insert
  and Open, a picture Copy image for Insert, a video Play for Open; on
  another machine no Open of a file. Too narrow a window keeps the word on
  Copy alone. Copied, by the button or a click on the link, Copy says ✓
  Copied a moment, in its own width. On Peek, or rested a second longer, the peek, on top
  of the strip from its left edge (its right edge near the window's): a
  picture or a video (jog's picture, a video's play mark and length, a
  picture's size in its corner), a file's lines, a folder's names; a URL
  has none. The pointer on its way from the link to the strip is followed,
  whatever lies between: the strip goes once it turns back or stops for
  300 ms. A selection's Copy is the same strip. Things to copy, not links, get the chip
  and the hand too: a size (5.7GiB, 6.7 GB, ls -h's 4.0K), a commit's hash,
  a UUID, an email address, a version (v0.30.5), a duration (3.4s, 2m30s),
  a time (2026-12-07T22:45:00Z, 23:47:05), a colour (#3E63DD); a
  click copies one; their strip is Copy and Insert (a hash's the ⌄ too). A
  colour (#3E63DD, #fff8, rgb(), rgba(), hsl(), hsla()) is shown as itself
  in the pane as Settings › Terminal, Color previews has it ("jot: colors in
  output" canvas): Background (the default: its colour behind it in a
  rounded box, its text black or white, a faint edge when it is close to
  the pane's own, a checkerboard under a see-through one), Soft background,
  Underline, Square (in the space before it), Mixed (the square; with no
  space, a hex's # drawn as its colour; else the underline) or Off. The
  pointer on one: its card at once, the colour and it as hex, rgb and hsl,
  each a click to copy (the one written lit).
  A bare name (ls's `src`) is a path when it is there, in the
  folder `ls DIR` listed.
- **The machine chip** (top left; the "jot: host switcher" canvas, H2,
  and M3 on the "jot: not built yet" canvas) opens two columns: the
  machines at the left, one icon for this one and the others, theirs a dot
  at the right (green up, amber connecting, red can't, grey connects when
  used), the one under the pointer at the right. Up: its workspaces two to
  a row (a click goes there), Not in a window and how many (a click lists
  them, each name once), New terminal. Down: its test, step by
  step (Name, Port, Login, jot), why in words and the fix when it is
  yours ("Check the key in a pane"). A red dot on the chip while any
  machine cannot be reached. The arrows move, Enter goes, Esc shuts.
- **Startup** (login.rs; Settings › General): "Open at login" is a file
  in the desktop's startup folder that runs `jot --login`, which brings the
  last session back unasked, its agents resumed (resume.rs). No root, no
  service: a user's systemd has no word of when there is a screen on every
  desktop (XFCE), and starts its own before one.
  "Start at boot" (boot.rs) is a systemd user service, jot.service: the
  session itself, started as the machine starts (Linger on), which brings
  the last session back with no window (server.rs bring_back) and stays
  up, empty or not, across jot restart. Windows and the quake window only
  show its terminals.
- **Themes** (themes.rs): a few of jot's own (Default, Default Light, the
  well known); the thousand and more of iTerm2-Color-Schemes not in jot but
  asked for once, in the picker (Ctrl K, Theme; Settings › Appearance, and a pane's More
  themes…), from then on searched there as typed, each shown as it is moved
  over. One taken is written to the themes folder beside config.toml, as
  Ghostty writes one; any Ghostty theme put there is listed (Yours).
- **Quake as a workspace** (the "jot: Quake as a workspace" canvas): each
  machine's quake window's terminals are its Quake, built in, first in its
  sidebar group (not a tab), its icon Solar's panel-top-open in gray (no
  workspace color): clicked, shown in this window too. Not renamed, not
  counted by Alt and a number nor gone to by Ctrl Tab.
- **The roamer** (roamer.rs; the RT boards of the "jot: not built yet"
  canvas): terminals of no workspace, one set for every window (and browser
  tab) of the session, shared as a workspace is, there as the
  workspaces change. Alt ` brings it up with you in it, goes into it when
  it is up, puts it away when you are in it. Docked right (first), bottom,
  left or top, the panes make room; "Float" in the pin's menu has it over them, in
  from its edge and away with the pointer as the sidebar is, staying while
  you are in it. Alt Shift ` goes round the sides. Its splits, sizes and
  zoom are its own (Alt V, S, arrows, Alt Shift F act on it when you are
  in it; Alt h j k l cross into it) and turn when it goes from a tall side
  to a wide one. A pane's header carried onto it moves the pane in, out of
  it back into the workspace, to the window's edge docks it there. Its
  first header starts with a pin, a button: its sides, Float, Put away (not in
  the ⋮). Put away, its button in the title bar says how it is (with the
  desktop's title bar, which has none, a slim
  tab keeps its place while something runs: amber when it waits, ✓ when done;
  the pointer on it looks, a click brings it up). In the sidebar it is over
  the workspaces; kept by the session (WorkspaceSpec.roamer), its place too,
  but for which window has the keys in it.
  Alt Shift R (Move to roamer, in the ⋮) takes the pane you are in there,
  split beside what is there, the roamer coming up with it; in the roamer,
  back beside the pane you left, in the workspace you are in. A workspace's
  only pane gone, a new shell in its folder stands in its place.
- **Ctrl K** (the "jot: Ctrl K and > rework" canvas, P1 to P5): one
  palette. Opened empty it is a map of where to go: Waiting (a program
  waiting on you), Recent (the panes you were in last), Workspaces,
  terminals no pane shows under their machine (grey, "Reconnect", when it
  is gone), Folders not open yet; a section's first few, "N more" for the
  rest. A pane is named as the sidebar names it (its mark, what it is on,
  its folder, what it runs and how long, its workspace's mark). **Up and
  down, the window behind goes there** (behind.rs): its workspace, the
  pane lit, scrolled to the line or the command found; a look only (no
  hook, no resize, nothing saved), put back on Esc, on typing and on the
  pointer. Opening and typing move nothing. Nothing opens in the list.
  Enter goes, Ctrl Enter beside, Alt Enter here. Typed, it finds in all of
  it, the commands that ran (Ran, a row each), the lines the panes printed
  (their own command lines and their titles not), the clipboard and the
  commands, a few of each in its section (workspaces, panes, folders, ran,
  output), the word lit wherever the row has it; a path
  or a link typed comes first with what to do with it; nothing found
  offers to run it. One chip in the field narrows
  it, typed as the first character, clicked at the foot, or Tab on a
  section: `>` Commands (the pane's own first, named for what it runs:
  "Restart cargo test", Copy its last output, Tell me when it ends; then
  switches drawn as switches; Theme and Font size; the rest folded by
  group), `@` Workspaces (workspaces, panes, folders, New), `#` Output
  (each pane's matching lines, newest first;
  Enter goes there, the pane's find on it), `$` Run (in a new
  pane beside, in this pane: after what it runs; the commands run before
  with ✓ or ✗, one picked put in the field). Backspace on an empty field
  takes the chip off; Esc clears the field, then shuts. Don't overdo
  chips: one in the field, and only Theme (shown as moved over, Esc puts
  it back) and an inline confirm (closing what still runs) as a step.
- **The clipboard history** (Ctrl Shift H, or Clipboard history in the
  palette; the "jot: clipboard history" canvas): all jot copies, newest
  first, kept across restarts (500, 30 days; pinned ones always), in a
  panel over the window as Go to anything is. A search; the rows grouped
  by Date, Session or Kind (Tab); a row one line (a colour's swatch, #
  for a hash, ↗ for a link, "+N lines" for a long one, its pane and when),
  its copy button and box on the pointer; the row shown whole on the
  right, a long one's first 14 lines and the rest folded. Enter copies,
  Shift Enter pastes. Rows picked (their boxes, Shift and the arrows)
  copy as one, joined by new lines, commas, comma and space, spaces,
  tabs, a JSON array or a Markdown list; a row of many lines can be
  joined so too. Saved sets (Ctrl S, a name) sit under Saved at the top,
  each with its join: a click copies it. Still to come: a calendar for
  when, and clusters.
- **Text selected with the mouse** (dragged over one row or many, a word
  clicked twice, a line three times): the selection a middle click
  pastes at once; for the clipboard, a copy button just below and right
  of where the mouse let go, as Google Docs and Notion have one ("Copy ·
  Ctrl Shift C"). Clicked, it copies and is a tick a moment, then goes;
  another click or a key typed puts it away. Ctrl Shift C copies too.
- **A pane scrolled back** ("2" and "5" on the "jot: scrolled back"
  canvas): with the keys (Alt Shift K J U D, G back down) or the wheel,
  off the bottom, its scrollbar stays up (where it is in what it holds)
  and a round ↓ sits at its foot, by the scrollbar; output printed below
  meanwhile puts a dot on the ↓ and a tick at the scrollbar's foot (no
  count). The ↓ clicked, Alt Shift G, or a key typed into the pane: back
  to the bottom, and both go.
- **Menus**: words only, keys dim at the right, `›` for a submenu, `✓` for
  what is in use, hairlines between groups. Right click gives one wherever
  something can be acted on (a bar, a pin, a tag). Verbs as Chrome and
  VS Code word them (Open, Open to the side, Open in new window, Rename…,
  Close, Kill), never an explanation ("it runs on") in the menu.
- **Buttons**: one filled (accent) button a screen; the rest a quiet lift.
- **Choices**: every option visible in one segmented switch, up to about
  five (a "recommended" mark on the option it means, not beside the label);
  a dropdown with `⌄` beyond that; a toggle for on and off.
- **Numbers**: a slider for a range where "about here" matters (quality,
  volume), its number beside it to type exactly; a stepper (`−  value  +`)
  for small counts and sizes.
- **Numbers and badges**: a terminal's number in an outlined box (sidebar
  rows, the quake window's tabs; not pane headers); a count in a
  pill only when it is a label (`current`).
- **Dropups** open from the foot bar's buttons, upward, their edges in line
  with the button.
- **The quake window** speaks the same language. A newer
  jot installed, its bar has the title bar's green "Restart to update" at
  the right, by hide (R1 on the "jot: not built yet" canvas), its icon
  alone where its words would take the tabs' room; its card opens over it
  (under it with the bar on top). Its pane headers are the
  standalone ones, one for one (no sidebar button in them). Its bar is
  simple: the machine at the far left, a block the bar's height; then the
  sidebar's rows laid flat as tabs (the program's mark, else the project's,
  else a dot; the name; the number, ringed while a pane here shows it),
  those on screen first, a hairline, the rest; then + and, at the right,
  hide. Details (folder, what runs) belong in the headers, not the bar.
- **Panes are cards** (P5a, "A the project chip first"): 8 px of ground
  between them and round them, the ground a step darker than the
  terminals; 8 px corners; a 1 px edge, a step lighter round the pane you
  are in. Their heads are 30 px, a breath off the terminal, the pane you
  are in a step lighter.
- **A pane's header** says where it is and what it does: the project's
  gray chip; the program running, its mark and, when the title says no
  more, its name; the title; the folder, dim (unless the name says it).
  Before its buttons how long the program has run once a minute has gone,
  or, back at the prompt, the last command without the `cd DIR &&` before
  it, ✓ or ✗ in gray, and its time. No number. The buttons (split right,
  split down, this pane alone, close) are on the pane you are in only;
  restart and minimize are in its menu. A port its programs listen on (a
  machine here's) is a quiet chip, ":5173" and the open mark, before what
  it is doing; a click opens it. A program saying how far along it is
  (OSC 7501's progress) draws a thin gray bar along the header's foot.

- **Machines** are config.toml's [[machine]] blocks (host, name, downloads,
  drop-folder, color, connect). Settings › Machines lists each as
  Workspaces does, an accordion: its badge as its panes show it, in its
  color, connected or not and why, ⋮ (Test, Remove), and a chevron; a
  click opens it in place (its fields, its color: Auto or an accent, shown
  at once on its badge here and in its panes), another closes it, Cancel
  puts the color back, Save writes the block in place.
- **Sending a file to another machine**: a path's menu, Send to › one
  level of machines, saved in that machine's Downloads folder (a name
  there kept, the new one name-2.ext). Moved with rsync over ssh, not
  jot's session. While it goes, the title bar says so before its panels (↑
  sending, ↓ coming in, how far, how many); a click lists them: Stop on
  the line of one going, a thin bar under it; Open, Show in folder, Copy
  path on one done; why, and Try again, on one that failed. A path on
  another machine is not opened here: copied, or sent.
- **Where a path is** ("jot: remote panes", boards 2 and 3): the machine
  its text is on. A jot machine's pane is that machine; `ssh host` typed
  in a pane here makes the rows it prints that host's, while it runs and
  after, and its header shows the host as a jot machine's does. A path
  there has a chip only when that machine says it is there (asked over
  ssh as the user has it set up, nothing installed there, never on the
  window's thread); its folder from its prompt's report, its title, or
  its login shell found by age. Never this computer's file of the same
  name: no Peek and no Open of it until it can be fetched. ssh within
  ssh is followed: the machine before is asked what is in front of its
  shell, and an ssh there is the next machine, its rows from then its
  own, the badge its name, reached as the user reached it (that machine's
  ssh on to it); the badge steps back as each ends. Each machine's badge
  has its own color, picked by its name and the same every day, or the
  one Settings › Machines gives it (Color: Auto or an accent; color in
  its [[machine]] block), its words dark or light by how light it is.
  Where jot cannot ask (mosh, no answer), a word with a slash is
  something to copy, as written.
- **A path selected by hand** ("jot: remote panes", boards 12 to 15): text
  selected that names a file or a folder on the machine it is on (as
  written, spaces and all; from the folder the listing above it lists,
  read off the screen where the shell does not mark its prompts, else the
  pane's folder there) is a chip: its strip is Copy, Copy file, Download
  (from another machine) and ⋮; its right click has the chip's rows over
  the pane's, its name and kind under Copy, Paste, Clear. Copy file puts
  the file itself on the clipboard (text/uri-list: a file manager or an
  upload pastes it), its path as the selection; from another machine it
  is fetched into this computer's drop folder first. jot's paste (Ctrl
  Shift V, Shift Insert) types its path, quoted, or once it has all come;
  Ctrl V stays the program's. A chip's menu has Copy file, Download,
  Copy contents (read there, up to 4 MB) and host:path in Copy as ›.
- **A chip dragged**: pressed on a path, a link or a thing to copy and
  moved a few pixels, its name follows the pointer as a small dark chip;
  the pane under it framed and dimmed, saying what letting go does:
  "Insert path" (a pane on the same machine: the path at its cursor,
  relative to its folder when under it, pasted, no Enter) or "Send to
  skyfall" (another machine: sent to its drop folder, its path
  pasted at that pane's prompt once all of it is there, the pane's
  header saying "↓ name · 43%" meanwhile). A file from the desktop does
  the same. The drop folder is jot's own, ~/.cache/jot/drop unless
  Settings › Machines says another (drop-folder), never Downloads, which
  is for Send to. A dropped file is named by what is in it (bar.txt as
  bar-3f9a1c2b7e.txt: md5 of the whole of a small file, else of its size
  and 64 KB from its start, middle and end), so two of one name never
  meet and one dropped again is not sent again. A folder goes whole, as
  one stream (rsync -rlpt, scp -r without rsync), named by its listing
  (each name, size and time) as dir-3f9a1c2b7e; dropped again, only what
  changed is sent. Files and folders keep their times (and permissions),
  so they sort there as they did here. Dropped at a prompt, its path is
  typed at once, as soon as its name there is known, under a ghost chip:
  a thin green ring filling, its name, the percent ("jot: remote panes",
  C1). Drop several, each has its own. Enter in that pane waits until
  all of them are there, then runs ("· Enter waits" in its header; Enter
  again: now; Esc or Ctrl C: it waits no longer); one failed shows the
  danger mark a moment and its Enter is not run. In a program on the
  whole screen (vim) nothing is typed until all of it is there. Pressed
  anywhere else, a drag selects.
- **The pane's right click** (RM5 on the "jot: not built yet" canvas):
  Copy, Paste and Clear side by side on top, always in the same place,
  words not icons, their keys on hover, Copy dim with nothing selected.
  Under them what was clicked on: text selected (Pin to Notes, Find in
  Tools), else a command, named small and dim (Copy output, Copy command,
  Run again, Edit command, Pin to quick bar), else nothing. Then Split ›
  and More ›. Text selected elsewhere in the pane leaves the rows about the
  command; Copy still copies it. Theme… is a list of its own, each shown
  on the pane as it is hovered. No Workspace and no Close here.
- **A chip's menu**: right click on a chip opens its own menu, not the
  pane's (right click anywhere else keeps the pane's). Its first row says
  what it is: the name, then dim the kind and its size or length (a
  colour's swatch before it), a hairline under it. Then what that kind
  is for first (Preview, Open in jog, Play in jog, Show frames, Open in a
  pane, cd here, Open in browser, Show QR code, Show commit), then Copy
  (dim "click", as a click copies), Copy as › (its rows each showing the
  value it copies, dim at the right, cut with … at the front for a path),
  Insert path, then Show in folder, Send to ›, Git ›. One level of
  submenus only. What needs a program that is not there (jog, ffmpeg,
  xclip, git) is left out, not greyed; so is what needs the file here
  for a path on another machine. A QR code, a picture or a video's
  frames show in a panel in the middle of the window, its name dim under
  it; a click or a key puts it away. Copy as › ends in Edit…: the
  prompt's flyout by the pointer, with a Copy button.
- **Chips at the prompt** (the "jot: editing commands" canvas; the
  prompt-chips setting, on by default): on the line typed at a shell's
  prompt, paths and links are chips, the text itself boxed where it is,
  never shortened. The shell keeps the line; jot reads it off the screen,
  so Tab and history are seen as they are. None without the shell's
  marks, under a full-screen program, or in Ctrl R's search. Their keys
  are the shell's own: ← or → at a chip's edge jumps all of it;
  Backspace right after one rings it and opens its flyout, a second
  deletes it; Esc leaves it as it was.
- **A chip's flyout**: a small panel under the line, keyboard first, one
  field and one list. A path: its whole text, then "In sub" and the
  files beside it (size and when, dim at the right); ↑ ↓ pick, typing
  narrows. A link: the field without its trackers and "Parameters 2"
  folded; Tab unfolds them, trackers struck out and dropped on Enter.
  Enter puts it back quoted as the pane's shell wants (tcsh and bash
  differ on ! and $); a word that needs none goes as it is. The keys it
  takes, dim at its foot.
- **@ at the prompt**: an @ where a word starts lists what the panes
  show ("Shown in your panes", newest first) then the folder's files
  ("Here"); the best match grey after the cursor, Tab or Enter takes it
  and it is a chip; Esc keeps what was typed. An @ inside a word is
  text; @@ is one @. The long-command editor has the same chips, flyout
  and @; Alt ↑ at an empty prompt opens the last command in it.

## Words

- **Say it once.** The workspace is said in the title bar's tabs alone (at the
  foot bar alone, when it is on and the tabs are not; then the title
  bar says the pane you are in); a thing's state is shown, not labelled.
- **No state labels.** Never "closed", "not open", "not saved", "(not
  shown)". A terminal is always running; we are only not looking at it.
- **No cribs.** Keys go in tooltips ("Close pane · Alt X"), not in a line
  of hints along the foot of a dialog.
- **Name things as people know them**: a pane is its project and folder
  first, the command it runs second. No counters like "4 new lines".
- **Plain verbs on buttons**: Restore, Convert, Save. Tooltips start with
  what the thing does.

## Working on it

- Mock first, on a design canvas, where comments can be left in place;
  build what is picked; show it running (screenshots under Xvfb) before
  calling it done.
- Each finished piece is committed and pushed.
- When a new part is needed, look for the jot part that already does the
  job (the foot bar, a menu, the sidebar row, a Settings row) before
  drawing a new one.
