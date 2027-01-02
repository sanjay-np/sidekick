# Shared contract

The parts of Sidekick meet here. Change this file first if a shared detail has to change.

## Character folder

`assets/<name>/` holds `pack.json` and one PNG sheet per clip. The app knows no character by name.

```json
{
  "format": 1,
  "name": "Placeholder",
  "credit": "text shown by --version and --check",
  "license": "short licence name",
  "height": 320,
  "faces": "right",
  "clips": {
    "idle": {
      "sheet": "idle.png",
      "cell": [384, 384],
      "columns": 4,
      "frames": 8,
      "fps": 8,
      "loop": true,
      "anchor": [192, 368],
      "head": [112, 48, 160, 140]
    }
  }
}
```

- All numbers are sheet pixels. Sheets are 8-bit RGBA PNG, straight alpha, transparent background.
- `height`: feet to top of the head, standing. The app scales everything by `wanted height / height`.
  Real art is rendered at 320, twice the default size of 160.
- `faces`: the way she looks in the sheets. The app mirrors for the other way.
- Frames fill the sheet left to right, then top to bottom. `cell` may differ per clip.
- `anchor`: the point put on her position. For ground clips it is on the floor between the feet
  (or under the seat). For `held` it is the point that hangs from the pointer.
- `head`: x, y, width, height of the head in the cell: the petting area.
- No visible pixel may touch the edge of its cell.
- Paths are plain file names inside the folder.

| Clip | Loops | Needed | Without it |
|---|---|---|---|
| `idle` | yes | yes | |
| `walk` | yes | yes | |
| `sit` | yes | yes | |
| `sleep` | yes | yes | |
| `happy` | no | yes | |
| `held` | yes | yes | |
| `fall` | yes | yes | |
| `land` | no | yes | |
| `blink` | no | no | `idle` |
| `look` | no | no | `idle` |
| `wake` | no | no | `idle` |
| `wave` | no | no | `happy` |
| `annoyed` | no | no | `idle` |
| `headphones` | no | no | `idle` |
| `listen` | yes | no | `idle` |
| `dance` | yes | no | `listen` |
| `sulk` | yes | no | `sit` |
| `sitdown` | no | no | she sits at once |
| `sitblink`, `sitlook`, `sitsway` | no | no | not done |
| `stretch`, `yawn`, `preen` | no | no | not done |
| `pat`, `sitpat`, `think`, `sitthink` | no, but may have `hold` | no | not done |
| `talk`, `sittalk`, `hark`, `sithark` | no, but may have `hold` | no | not done |
| `sitread`, `sittea`, `sitlaptop` | no, but may have `hold` | no | not done |
| `dizzy`, `rock`, `sneeze`, `trip` | no | no | not done |
| `turn` | no | no | she turns at once |
| `nod` | no | no | she sleeps at once |
| `cheer`, `slump`, `nightwave` | no | no | `wave` |

`walk` may carry `"stride": px`: how far she moves in one loop, so her feet don't slide.

`"hold": [first, end]` in a clip that may have it: the frames from `first` up to, not including, `end` repeat for as long
as it lasts; then the rest is played. `end` has to be a frame of the clip, and look like `first`.

## Desktop interface (`src/desktop/mod.rs`)

Coordinates are logical pixels from the top left of the area she may use (panels excluded where the
system says so). The backend handles scaling.

```rust
pub enum Button { Left, Right, Other }

pub enum Event {
    /// The usable area changed (also sent once at the start).
    Area { width: f64, height: f64, scale: f64 },
    Down { button: Button, x: f64, y: f64 },
    Move { x: f64, y: f64 },
    Up { button: Button, x: f64, y: f64 },
    /// The pointer left everything that is drawn. Not a sign of the user.
    Leave,
    /// The user left, or came back.
    Away,
    Back,
    /// Only between `type_here(true)` and `type_here(false)`.
    Key(Key),
    /// An input method shows other unfinished text: see `unfinished`.
    Unfinished,
    /// The wheel turned over her or what is around her, in logical pixels: down is positive.
    Scroll { by: f64 },
    /// The keyboard went to another window.
    Unfocused,
    Closed,
}

/// `Event` stays `Copy`: composed text comes as several `Char`s.
pub enum Key {
    Char(char), Enter, NewLine, Escape, Backspace, BackWord, Delete, DeleteWord,
    Left, Right, WordLeft, WordRight, Up, Down, Home, End, PageUp, PageDown, ClearAll,
    /// Only inside a backend: what is pasted arrives as `Char`s and `NewLine`s.
    Paste,
}

/// One picture, premultiplied, 4 bytes a pixel in B, G, R, A order, in device pixels.
pub struct Sprite { pub width: u32, pub height: u32, pub pixels: Vec<u8> }

pub trait Desktop {
    /// Show `sprite` with its top left corner at (x, y). Clicks count only where it is visible.
    fn show(&mut self, sprite: &std::rc::Rc<Sprite>, x: f64, y: f64) -> anyhow::Result<()>;
    fn hide(&mut self) -> anyhow::Result<()>;
    /// Wait for events, at most `timeout`. While a button is held, moves outside her count too.
    fn wait(&mut self, timeout: std::time::Duration) -> anyhow::Result<Vec<Event>>;
    /// Change how long the user has to be idle before `Away`.
    fn nap_after(&mut self, limit: std::time::Duration);
    /// Take the keyboard, or give it back. She takes it only while her chat is open.
    fn type_here(&mut self, on: bool) -> anyhow::Result<()>;
    /// What an input method is composing, and where the caret is in it, in bytes.
    fn unfinished(&self) -> (&str, usize);
    /// Where the caret is on the screen (x, y, height), for the input method's window.
    fn caret_at(&mut self, caret: (f64, f64, f64));
}
```

Keys follow the user's layout, with dead keys and Compose. They repeat as the desktop says. Enter is `Enter`;
Shift+Enter and Ctrl+Enter are `NewLine`; Ctrl+Backspace is `BackWord`; Ctrl+U is `ClearAll`; Ctrl or Alt with
other letters gives nothing. Without `type_here` no key ever reaches the app. A click in another window takes the
keyboard away: `Unfocused`. A click on her chat takes it back.

**Pasting:** Ctrl+V, Ctrl+Shift+V, Shift+Insert or a paste key. Only text, at most 64 KiB and 20,000 letters, and it has
to arrive within 2 seconds. The clipboard is read at no other time.

**Touch:** the first finger is the pointer (`touch.rs`). A tap is a left click; moving more than 10 pixels drags; half a second
without moving is a right click. X11 servers turn touches into clicks by themselves, without the hold.

**Input methods:** text-input-v3 on Wayland, only between `type_here(true)` and `type_here(false)`. Unfinished text is drawn
underlined at the caret and isn't part of the question until it is finished. X11 has none: the libraries for XIM can
bring her down with a bad message.

The backend is chosen by what the running system offers, never by the desktop's name.

## Around her (`src/overlay.rs`) and from outside (`src/message.rs`, `src/control.rs`, `src/lock.rs`)

The bubble, menu and hearts are drawn into the same picture as her, so the backends know nothing of
them. Other threads reach the main loop only through `message::Post`. The types are in those files.

## Command line

| Option | Meaning |
|---|---|
| `--pack DIR` | character folder |
| `--height PX` | 96 to 320, default 160 |
| `--backend auto\|wayland\|x11` | default `auto` |
| `--check [DIR]` | validate a character folder and exit (non-zero if bad) |
| `--version` | version, then the pack's credit line |
| `--nap-after SECONDS` | default 600 |
| `--seed N` | repeatable behaviour |
| `--still` | never start walking, sitting or napping unasked (for tests) |
| `--log` | one JSON object a line on stdout, below |
| `--allow-multiple` | run even if another copy is running in this session |

With `--still` she naps only if `--nap-after` is given too.

### Commands to a running Sidekick

| Command | Meaning |
|---|---|
| `sidekick say [--from NAME] [--key KEY] [--for SECONDS] [--mood glad\|sad\|plain] TEXT...` | she shows it in a bubble; `-` reads the text from stdin; `--for 0` stays until clicked |
| `sidekick unsay KEY` | takes that note back |
| `sidekick remind WHEN TEXT...`, `sidekick forget NUMBER` | see Errands; `remind` prints the time it understood |
| `sidekick reminders` | lists them, from her file: she need not run |
| `sidekick focus [MINUTES] [WHAT...]`, `sidekick focus end` | default 25 minutes, at most 240 |
| `sidekick status` | she tells what is going on |
| `sidekick hide`, `sidekick show` | |
| `sidekick quiet [MINUTES\|off]` | hold notes, default 60 minutes |
| `sidekick quit` | |
| `sidekick hook opencode` | reads what our OpenCode plugin sends on stdin; see below |
| `sidekick hook codex` | reads local Codex hook events from stdin |
| `sidekick hook claude` | reads a Claude Code hook's JSON on stdin; see below |

They exit 0 when she took it, 1 when she isn't running, 2 when the command is wrong.

Socket: `$XDG_RUNTIME_DIR/<session>.sock` (`/run/user/UID` when unset), `<session>` as in
`control::session()`. Without `WAYLAND_DISPLAY` and `DISPLAY`, as in a cron job, the command takes
the only socket of this user there is. One JSON object a line each way:

```json
{"cmd":"say","text":"build finished","from":"make","key":"build","seconds":10,"mood":"glad"}
{"ok":true}
{"ok":false,"error":"text is empty"}
```

Text is plain: control characters go, except line breaks; longer than `MAX_TEXT` ends in "…".

**Hooks never get in the way.** `sidekick hook` prints nothing, always exits 0 and gives up
after a fraction of a second, whether or not she runs. (A wrong agent name is the one exception.) It passes on what happened and the name of the
project folder, never what was typed, answered or run.

Codex uses `UserPromptSubmit` to start tracking a turn and `PermissionRequest` to show an approval request.
`PostToolUse` clears the request. `Stop` finishes the turn, while `Interrupt` and `SessionEnd` clear the activity
silently. The hook returns no permission decision. A single failed tool call does not end a turn.

## Errands (`src/errands.rs`)

What she does for the user. She is there for them, not the other way round.

- **Reminders** have a number that is never used twice. A due one becomes a note with the key `reminder:N`, and stays in the
  file until its bubble is clicked: one that nobody saw is told again after a restart. More than two minutes late, it
  says when it was for. At most 50, at most a year ahead. Hidden, she comes back for one, unless notes are held.
- **Focus**: one session at a time. Meanwhile usual notes wait. At the end she cheers, then tells what waited.
- Both go by the wall clock and are kept in `$XDG_STATE_HOME/sidekick/errands.json`, readable for the user alone. With
  `--allow-multiple` she keeps them in memory only.
- **Working along**: during a focus session, or when a coding agent's turn has taken 5 seconds, she sits down with `sitlaptop`
  for a minute or more at a time, now and then with `sittea`, and doesn't stroll. This comes before music. An agent that waits
  for the user, or hasn't been heard of for 30 minutes, doesn't count. Not with `--still`.
- **Breaks**: when the user has been there for `break_minutes` (90; 0: never) without leaving or locking the screen, she
  suggests one. Not while hidden, held quiet or in a focus session, whose end counts as one.
- **What's going on** (`status`, and in the menu): agents that wait, then those at work, the focus session, the next
  reminder, and how many notes are held. It is put together here, without the model.

## Notes

- A note has a rank. `Usual` ones wait during a focus session and "do not disturb". `Wanted` ones, reminders, come through a
  focus session and are never dropped. `Asked` ones, the answer to something the user just did, come at once and
  aren't shown again.
- One bubble at a time, those wanted most first, then the oldest. A note with the same key replaces the old one, shown or waiting.
- Notes wait while she is hidden, held quiet, asleep, or the user is away or has the screen locked.
  After an hour of waiting a note is dropped.
- A click on the bubble closes it.
- Around a bubble: she gets up, walks at most 2.5 seconds towards the middle half of the screen if she
  is outside it, then waves and the bubble opens. She stays there while it is open.
- `mood`: with `glad` news she cheers (`cheer`), with `sad` news she hangs her head (`slump`), instead of waving. A coding
  agent that has finished is glad news; one that stopped with an error and a failed GitHub run are sad.

## Menu

A right click on her opens it, another one closes it, as does choosing (except Talk mode and the size buttons),
clicking her, or 1.5 seconds with the pointer off everything drawn. She stands still meanwhile and no
bubble is shown.

Items: talk (with the chat on), talk_mode (with voice on), status, remind (with the chat on: opens the box with the beginning of a sentence), focus (or
end it), hide, quiet (or end it), smaller, larger, settings, quit.

`settings` turns to a second page: `activity`, `music` (if the character can listen), `breaks`, `attention`, `aloud` (with the voice on),
`back`. A click there goes to the next value, which counts at once, and the menu stays open.
Both pages are equally wide and end at the same height, so the pointer stays on the menu.

What is chosen is kept in `$XDG_STATE_HOME/sidekick`, one file for each setting (`height`, `activity`, `music`, `breaks`,
`attention`, `voice_replies`), with what the config said then. Once the config says something else, that counts. The config file is
never written.

## Music

While a media player on this computer plays (MPRIS, any player), she puts headphones on and listens.
Now and then she dances for a while. Little notes drift up beside her head.

- `headphones`: from the first picture of `idle` to the first of `listen`: she puts them on. Played
  backwards to take them off. `listen` and `dance` have them on in every picture, start from the same
  pose, and loop.
- She starts when music has played for 2 seconds and stops when it has been silent for 4, so that a
  change of track or a skipped video doesn't matter. If she sits, she gets up for it; anything else she
  finishes first.
- Meanwhile she doesn't stroll, sit, blink or look about (`listen` has its own blinks). Everything
  else goes on as always: notes, petting, dragging, naps, hiding, the menu. Afterwards she puts the
  headphones on again if music still plays.
- She dances for 8 to 20 seconds, every 30 to 90 (`calm`: 90 to 240, `lively`: 15 to 45). Not at night,
  with `--still`, while a bubble or the menu is open.
- Only whether something plays is read, never what. `playerctld` only repeats others and is skipped.
- Settings: `music = true`, `music_ignore = ["name"]`: players whose MPRIS name contains it.

## Small things she does by herself

- `sitdown`: from the first picture of `idle` to the first of `sit`. Played backwards to get up. She gets up first
  for a note, for music and to ask for attention, but goes to sleep where she sits.
- While she sits she blinks, looks about (`sitlook`) or rocks and hums (`sitsway`), every few seconds. These start and end
  at the first picture of `sit`.
- Standing, she stretches, yawns, sees to her hair (`preen`), rocks on her heels (`rock`) or, rarely, sneezes (`sneeze`), every 35 to 110 seconds (`calm`: 90 to 240, `lively`: 15 to
  45, at night 60 to 200): by day mostly the hair and her heels, at night mostly yawns, never the same twice in a row. After sitting
  for more than 25 seconds she stretches every other time.
- **Pastimes**: four times in ten that she sits down, she takes a book, a cup of tea or a tiny laptop (`sitread`, `sittea`,
  `sitlaptop`) for 15 to 45 seconds, never the same twice in a row. She puts it away early for a note, music, the menu, a
  click or a stroke, and when the user leaves.
- `turn`: before she walks the other way; from the first picture of `idle` to its mirror image.
- `trip`: on one stroll in 25, not at night, she stumbles after a few steps; it starts from the first picture of `walk`.
- `nod`: when the user has left she sits down and nods off, from the first picture of `sit` to the first of `sleep`. Behind
  a locked screen she sleeps at once.
- None of that with `--still`, under an open menu or chat, or with a bubble open; blinking and looking about go on.

## Touch

- **Stroking**: the pointer turns round on her head twice within 1.2 seconds, without a button. She leans into it (`pat`, or
  `sitpat` when seated), with hearts, until 0.6 seconds after the last stroke. It counts as attention and ends sulking. A
  pointer that only passes is nothing.
- **Dizzy**: shaken to and fro five times within 1.8 seconds while held, or thrown faster than 1800 pixels a second, she
  is `dizzy` once she has landed.
- **In the chat**, while the box is open: a hand at her ear while the microphone is on (`hark`, `sithark`), a hand at her
  chin until an answer begins (`think`, `sitthink`), and her mouth moves while it is read aloud (`talk`, `sittalk`).

## Attention

Only if it is switched on: if the user is there but doesn't touch her for a long time, she asks for attention.

- After `attention_minutes`, 60 if switched on in the menu, she waves. After a twelfth of that time, 5 minutes, she waves
  again. After as long again she is `annoyed` once and then sulks: `sulk`, in a loop, on the spot.
- She sulks until she is petted, stroked or touched in any other way, music plays, she is hidden, or she falls
  asleep. Petting her then is as always: `happy`, with hearts. Notes are told as always; afterwards
  she sulks on.
- Touched means a click, a drag or stroking her head: the pointer may cross her by chance.
- The time starts again whenever she is touched, a bubble is clicked, she wakes up or is called back,
  and when music, the night or "do not disturb" ends.
- Not at night, while held quiet, with music, with `--still`, or while the menu or a bubble is open.
- Setting: `attention_minutes = 0`: she never asks.

## Alerts (`src/alerts.rs`)

She tells about these in a bubble. Each has its own key, and is taken back when it is over.

| Key | When | Text stays |
|---|---|---|
| `battery` | not charging, at 20 % and again at 10 % | the usual time; at 10 % until clicked |
| `disk` | a disk with `/` or the home folder has less than 5 % free, at most 20 GB | until clicked |
| `github` | a workflow run of the user's failed | the usual time |

- Battery and disk are read once a minute from the system itself, without any service.
- An alert comes once. It comes again only after the battery was charged, or a quarter more space than
  the limit was free. Disks that can't be written to don't count.
- GitHub is asked through the user's own `gh` program every 5 minutes, only for the notifications that
  GitHub itself makes for failed runs. What was there when she started isn't told. Without `gh`, a login or
  a network she stays silent. Nothing is marked as read.
- Settings: `battery = true`, `disk = true`, `github = false` (it uses the network and the user's login).

## Chat (`src/chat.rs`)

She talks through the user's own OpenCode 2 server on this computer.

- **Who she is:** `PERSON` in `chat.rs`, a partner at work. Its hash is kept with the conversation, and a changed one
  begins a new conversation. It is written when she starts, since a running server takes some seconds to notice.
- **What she knows:** before each question stands a note in square brackets: the time, the reminders with their numbers, the
  focus session, and which agents work or wait. It goes wherever the question goes, so it has no names of folders.
- **What she can do:** the model may end an answer with lines such as `@remind 20m call Ram`, `@forget 3` or `@focus 25`. The
  `Sieve` takes them out while the answer comes, she obeys them, and the box shows what was really done, or why not.
  Nothing else can be ordered: reminders and focus sessions are all an answer can change.
- A question like "remind me in 20 minutes to …" is understood here and never sent.
- **Safety:** her session can't use any tool. The session and her own agent have two rules: `* * deny`, then
  `read * ask`. The rules are read back before every message; if they aren't there, nothing is sent. Every permission
  or question that comes up is turned down.
- Why `read` asks instead of being denied: OpenCode's free models refuse a session whose `read` is fully denied, with
  "Free usage limit reached" (anomalyco/opencode issue 51241). Files outside her folder also need `external_directory`,
  which is denied, and a saved "always allow" never overrides a deny. Back to a plain deny once that is mended.
- Her agent is defined in `opencode.json` in a folder of her own, `$XDG_DATA_HOME/sidekick/chat`, which she writes. That is
  also the session's folder, so no project of the user's is read. The user's OpenCode settings are never changed.
- Address and password come from `$XDG_STATE_HOME/opencode/service.json`, and only an address of this computer counts.
  They are never logged. If no server answers she runs `opencode service start`.
- `GET /api/event` tells of all sessions: it is open only while she waits for an answer, and what belongs to another
  session is dropped unread. The end of a stopped answer can come after the next question was asked, so nothing counts
  until `session.inbox.delivered` names her question; only a failure does, for a question can fail before that.
- If she loses the thread in the middle of an answer she tells OpenCode to stop it.
- What is said is never logged, `--log` included. It is kept by OpenCode, as all its sessions are.
- She has one conversation at a time. Its id is in `$XDG_STATE_HOME/sidekick/chat.json`. "New chat" begins another.
- The box: what the user last asked, her answer as it comes, and a line to type in. Enter sends. Escape stops an answer;
  otherwise it closes the box and keeps the draft. The wheel and Page Up/Down scroll the answer.
- While it is open she stands still beside it, thinking of nothing else: no notes, no strolls, no naps unless the user leaves.
- An answer that comes when the box is closed is told as a note with the key `chat`.
- Commands: `sidekick chat` opens or closes the box, `sidekick ask TEXT` opens it and asks, `sidekick chat new`.
  Also a menu item, and a double click on her.
- Settings: `chat = false` (messages leave the computer), `chat_model = ""`: "provider/model", else OpenCode's default.

## Voice (`src/voice.rs`)

She listens and speaks on this computer alone, through a helper process: `sidekick --voice-worker NAME PITCH LANGUAGE`. The line
protocol and the measurements are in [VOICE-PLAN.md](VOICE-PLAN.md).

- **The microphone is open only while the box shows it.** `pw-record` (or `parec`) runs from `listen` until the pause after
  speaking, `finish` or `cancel`, and dies with the helper, which dies with her. Closing the box, hiding, locking the
  screen and leaving all cancel. The rigs check that the program is really gone.
- Before it opens, `wpctl` (or `pactl`) is asked whether it is muted. Then she says so, and it stays closed. If neither
  can tell within half a second, she listens as usual.
- Sound stays in memory, the helper leaves no core dumps, and its stderr is thrown away. Only the text goes to the chat.
- The library is opened at run time from `$XDG_DATA_HOME/sidekick/voice`: she builds and runs without it. Its structs are
  written by hand in `sherpa.rs`; `tools/voice/layout.c` prints the sizes a unit test compares them with. Another version
  of the library needs both checked again.
- `sidekick voice install` takes only files whose SHA-256 is built in. It fetches the listening model for `voice_language`:
  one for English, one for all others (`listen`, `listen-all`). What is there already is kept.
- The model for the others can't be told the language. If the letters don't fit it, she hears the same sound again
  (`letters.rs`).
- The helper starts when it is needed and ends after two quiet minutes.
- Beginning to talk stops an answer that is still coming, and her voice. Text heard while she is busy goes into the line.
- Chat answers are read aloud only while the box is open, for `voice_replies`: spoken questions, all, or none.
- Talk mode is on when `voice_replies` is `always`. It includes typed questions and action confirmations.
  Switching it off selects `spoken` unless the config specifies `never`. It never opens the microphone.
- In Talk mode each `Asked` bubble is read once when it appears, including the status and focus replies.
  It stays up through playback. Dismissing it stops speech. Other notes stay silent.

## Night

Between `night = "22:00-07:00"` she strolls less, sits more and naps after half the usual time.
When the user comes back she waves with her eyes half shut (`nightwave`).

In the morning, from the end of the night but only between 5:00 and 11:00, she greets the user once: she stretches and
waves, or just waves if she had been asleep. Not with `--still`, nor with `night = "off"`.

## `--log` lines (the test rigs read these)

```json
{"event":"start","backend":"wayland","idle":"ext-idle-notify","area":[1920,1160],"scale":1.0}
{"event":"state","t":12.3,"state":"walk","facing":"left","x":812.0,"y":1160.0,"box":[740,980,144,180],"head":[780,1000,70,60]}
{"event":"input","t":12.9,"kind":"down","button":"left","x":801.0,"y":1022.0}
{"event":"hidden","t":14.0}
```

```json
{"event":"bubble","t":20.0,"open":true,"text":"build finished","from":"make","more":0,"box":[700,880,240,70]}
{"event":"bubble","t":26.0,"open":false}
{"event":"menu","t":30.0,"open":true,"items":{"hide":[700,800,200,30],"quiet":[700,830,200,30]}}
{"event":"menu","t":33.0,"open":false}
{"event":"height","t":31.0,"height":180}
{"event":"setting","t":32.0,"name":"music"}
{"event":"chat","t":40.0,"open":true,"turn":"thinking","ear":"off","speaking":false,"box":[640,700,348,130],"spots":{"new":[850,706,80,24],"close":[950,706,24,24]}}
{"event":"chat","t":49.0,"open":false}
```

`state` is written on every state change and at most twice a second while she moves. `x`, `y` is her
anchor; `box` is the visible part of her and `head` her petting area, both x, y, width, height in the
same coordinates. States are the clip names plus `thrown`.
`menu` with `open: true` is written again when the page changes. `idle` in the first line is `ext-idle-notify`, `screensaver` or `touch` (time since she was last
touched). `chat` is written when the box opens or closes and when `turn` changes, or `ear` (`off`, `opening`, `open`,
`thinking`) or `speaking`. `turn` is `none`, `thinking`,
`answering`, `done` or `failed`. Notes with the key `chat` are logged without their text. `input` is written when a button goes `down` or `up`.
