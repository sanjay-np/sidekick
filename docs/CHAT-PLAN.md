# Plan: chat through OpenCode

Not built yet. Checked against OpenCode 2.6.7 on 2026-12-27, from its API description only: no message has been sent.

## What the user gets

- A shortcut (`sidekick chat`), a menu item "Talk to me" or a double click opens a text box beside her.
- Enter sends, Shift+Enter makes a new line, Esc closes and keeps the draft, Esc during an answer stops it.
- She shows that she is thinking, then the answer appears in her bubble as it is written. Long answers scroll.
- The conversation goes on until "New chat". An answer that comes after the box was closed waits as a note.
- `sidekick ask TEXT` does the same from a terminal.

## How

- `src/chat.rs`, a thread like `music.rs`, talks HTTP to OpenCode's own server on 127.0.0.1. Address and password are
  those of `opencode service`; the password is never logged or copied.
- One session of her own: `POST /api/session` with a title, `metadata` and `permissions`; then `/prompt`, `/interrupt`.
- Answers come from `GET /api/event` (`session.text.delta`, `session.execution.*`). That stream carries every session, so
  it is open only while she waits for an answer, and all but her own session is dropped unread.
- Who she is, and that she answers briefly, goes in as an instruction entry (experimental in the API) or her own agent.
- Our OpenCode plugin has to skip her session, or she would announce her own answers.
- The server uses about 400 MB while it runs. It is started only when the user first talks to her.

## What she may do

OpenCode's default agent may do everything without asking (`* * allow`). Her session therefore gets
`{action: "*", resource: "*", effect: "deny"}`: she can only talk, not read files or run commands. If a permission is
asked for anyway, she rejects it. (Changed on 2026-12-27: `read` asks, and gets a no. See CONTRACT.md, Chat.) If the rules can't be set or don't hold in the trial, chat isn't built this way.

## Typing

Nothing in the app takes keys today. Wayland: keyboard interactivity on the layer surface, only while the box is open,
and libxkbcommon for layouts (Nepali layouts included). X11: input focus on her window. Input methods such as fcitx and
ibus need another protocol and come later.

## Steps

1. Trial: a session with everything denied, against the real server. Does it stream, do the rules hold, what does it cost?
2. `chat.rs` with a pretended server for tests, and `sidekick ask`, with answers in the bubble.
3. Text box and longer, scrolling bubble on Wayland. Pictures for approval.
4. The same on X11. All six test desktops.
5. Install, then the shortcut in the user's own niri config, after asking.

Later: tools with a "hold to allow" button, fcitx and ibus, voice.

## Settings

`chat = false` unless switched on, since messages leave the computer; `chat_model = ""`: OpenCode's default.
