# Sidekick

<p align="center">
  <img src="docs/images/hello.webp" width="260" alt="She waves, hops, puts on headphones and dances">
</p>

A sidekick who lives along the bottom of your screen and works beside you. She reminds you of things, holds
your notes while you focus, tells you when a coding agent needs you or a build is done, and thinks along when
you talk to her. While you or your agents work she sits down with her laptop. Works on Linux, on Wayland and
X11, with no particular desktop needed.

She is **Unity-chan**, © Unity Technologies Japan/UCL. This is an unofficial fan project: it is not
made, sold or endorsed by Unity Technologies Japan.

The menu, settings, chat and speech bubbles follow your desktop’s light or dark mode, even while open.
If the desktop Settings portal has no preference or is unavailable, Sidekick uses light mode.

## Working with her

| Do this | She does this |
|---|---|
| Double-click her body | opens the chat, if it is [switched on](#talk-to-her) |
| Right-click her | opens her menu |
| Choose "What's going on?" | tells which agents work or wait for you, what you focus on and what comes next |
| Choose "Remind me…", or write "remind me in 20 minutes to call Ram" in the chat | reminds you |
| Choose "Focus for 25 minutes" | holds her notes and works along until the time is up |

<p>
  <img src="docs/images/menu.png" width="400" alt="Her menu: talk to me, talk mode, what's going on, remind me, focus for 25 minutes, hide for 1 hour, do not disturb for 1 hour, size, settings, quit">
  <img src="docs/images/settings.png" width="400" alt="Its settings: activity, listen to music, suggest breaks, ask for attention, read answers aloud, back">
</p>

The same from a terminal or a script:

| Command | |
|---|---|
| `sidekick remind 20m call Ram` | also `1h30m`, `15:30`, `3pm`, `tomorrow 9:00` or `2027-01-04 9:00` |
| `sidekick reminders`, `sidekick forget 3` | lists them with their numbers; takes number 3 back |
| `sidekick focus 50 the report` | 25 minutes if you don't say how long; `sidekick focus end` ends it sooner |
| `sidekick status` | the same as "What's going on?" |

- **Reminders** stay until you click them away, also if you were gone or she was restarted in between. If she is
  hidden she comes back for one. "Do not disturb" holds them too; a focus session doesn't. Each comes once.
- **Focus:** everything else waits until the end, such as news from your coding agents.
- **Breaks:** when you have been at it for 90 minutes she suggests one. `break_minutes` changes that.
- She keeps all this on your computer, in `~/.local/state/sidekick/errands.json`. With the chat on, the model is told
  your reminders along with each question; see [Talk to her](#talk-to-her).

## Let her tell you things

<img src="docs/images/bubble.png" width="420" alt="She waves; a bubble from make says that the build finished">

Any program can have her say something:

```sh
make; sidekick say "build finished"
sleep 240; sidekick say --from Kitchen "tea's ready"
```

She waves and shows it in a bubble; click the bubble to close it. For good news she cheers instead, and
for bad news she hangs her head:

```sh
if make; then sidekick say --mood glad "build finished"; else sidekick say --mood sad "build failed"; fi
```

If you are away, hide her or hold her notes, she keeps them for an hour, and those with
`--for 0` for eight.

| Command | |
|---|---|
| `sidekick say TEXT...` | `-` reads the text from stdin |
| `sidekick say --for SECONDS ...` | how long it stays; `0` until you click it |
| `sidekick say --from NAME ...` | who it is from |
| `sidekick say --key NAME ...` | a later note with the same key replaces this one |
| `sidekick say --mood glad ...` | good news; `sad` for bad news |
| `sidekick unsay NAME` | takes the note with that key back |
| `sidekick quiet 30`, `sidekick quiet off` | holds notes for 30 minutes, or no longer |
| `sidekick hide`, `sidekick show`, `sidekick quit` | sends her away, calls her back, closes her |

### Coding agents

She can tell you when a coding agent needs your OK, and when a turn of more than 30 seconds is done: she
cheers if it finished and hangs her head if it stopped with an error.
She learns only what happened, the session's id and the name of the project's folder, never what was
typed, answered or run.

**Codex** — For local sessions, copy [codex-hooks.json](packaging/codex-hooks.json) to
`~/.codex/hooks.json` (or `$CODEX_HOME/hooks.json`). If that file exists, append the groups under
each event in `hooks` to the corresponding lists. Open `/hooks` in the Codex CLI to review and
trust the six Sidekick commands. They use `~/.local/bin/sidekick`.

She follows the turn, tells you when Codex requests approval, and clears the request after a tool
runs or the turn ends. An interruption or session exit clears the activity without a completion alert.
You still make all approval decisions in Codex. See the [Codex hook guide](https://developers.openai.com/codex/hooks/).

**OpenCode 2:** copy the plugin and restart OpenCode.

```sh
mkdir -p ~/.config/opencode/plugins
cp packaging/opencode-sidekick.js ~/.config/opencode/plugins/
opencode service restart
```

**Claude Code:** merge the `hooks` from [packaging/claude-hooks.json](packaging/claude-hooks.json) into
`~/.claude/settings.json`.

To stop it, delete the plugin or those hooks.

### Warnings

She warns you when the battery runs low and when the disk with your system or home folder is nearly full.

With `github = true` in her settings she also tells you when one of your GitHub Actions runs failed. She
asks GitHub every 5 minutes through your own [`gh`](https://cli.github.com), so log in with `gh auth login`
first. She only reads the notifications GitHub makes for you, so failed workflows must be switched on under
Settings → Notifications → Actions there, for "On GitHub".

## Talk to her

<img src="docs/images/chat.png" width="440" alt="Her chat box with a question, her answer and a line to type in">

With `chat = true` in her settings you can ask her things. She answers through your own
[OpenCode 2](https://opencode.ai), which has to be installed; she starts its server if it isn't running.
What you type goes to the model OpenCode uses, or to the one in `chat_model`.

Open the box with a double click on her body, from her menu or with `sidekick chat`. The command opens and
closes it, so it is the one to put on a key. In niri:

```kdl
Mod+S repeat=false { spawn "/home/YOU/.local/bin/sidekick" "chat"; }
```

| Key | |
|---|---|
| Enter, Shift+Enter | send; a new line |
| Escape | stops an answer that is coming, otherwise closes the box |
| Up, Down, Page Up, Page Down, the wheel | scroll the answer |
| Ctrl+V, Shift+Insert | paste text |

Ask her to remind you, to take a reminder back or to start a focus session, in your own words: she does it and
shows what she did. With every question the model is told the time, your reminders, your focus session, and
which coding agents work or wait and for how long, but not the names of your projects. A plain "remind me in 20 minutes
to …" she understands by herself, and the model never sees that sentence.

While she looks for an answer she has a hand at her chin. If you close the box early, she tells you the
answer in a bubble; click it to get back. `sidekick ask TEXT` asks from a terminal or a script, and
`sidekick chat new` begins a new conversation.

Beyond that she can only talk: in her conversations every tool of OpenCode is denied but reading, which has to ask her first, and she
always says no. (OpenCode's free models refuse a conversation without it.) She checks these rules before each
message. She can't read your files, run commands or see your screen. The conversation is kept by OpenCode
like any other of yours, under the folder `~/.local/share/sidekick/chat`.

Input methods such as fcitx and ibus work in the box on Wayland desktops that offer them to apps (the protocol
is text-input-v3), but not on X11 or GNOME.

### Talk aloud

She can also listen and speak, in English or [another language](#other-languages). All of that happens on
your computer: no sound leaves it or is saved, and only the written question goes to the model. You need PipeWire or PulseAudio, a 64-bit PC
(x86-64, with glibc) and 700 MB of free disk while installing, 322 MB afterwards.

```sh
sidekick voice install     # downloads 286 MB from the sherpa-onnx project
```

Then set `chat = true` and `voice = true` in her settings and restart her. `sidekick talk` opens the microphone;
in niri:

```kdl
Mod+Shift+S repeat=false { spawn "/home/YOU/.local/bin/sidekick" "talk"; }
```

- Speak when the box says "Listening…"; she cups her ear. When you pause, she sends it; the same key or
  Enter sends it sooner, and Escape forgets it. The microphone in the box does the same as the key.
- The microphone is open only while the box shows it. If it is muted, she tells you instead of listening.
- Right-click her and switch **Talk mode** on to hear every chat reply, even when you type. This sets
  **Settings → Read answers aloud** to **always**. She remembers the choice across restarts.
- Talk mode also reads “What's going on?” and focus confirmations aloud. Click the bubble to stop her.
  Reminders and incoming notifications stay silent.
- With Talk mode off she normally speaks only when you ask by voice. Choose **never** in Settings for silence.
- The microphone stays off until you open it. Escape stops her voice, and so does closing the box.
- `voice_name` chooses one of five voices and `voice_pitch` raises it by so many half tones.

A helper process does the work. It needs up to 600 MB of memory for English, and is gone after two quiet minutes.
`sidekick voice status` tells whether the download is there, and `sidekick voice remove` deletes it.

#### Other languages

Set `voice_language` in her settings, then run `sidekick voice install`, also if you did before. For all languages but
English she listens with a different model: 467 MB to download in all, 547 MB afterwards, 1.2 GB while
installing, and up to 900 MB of memory while she uses it.

Expect more mistakes than in English. With 20 recordings of real people for each language, she got so many words wrong:

| English | Spanish | German | Hindi | Nepali |
|---|---|---|---|---|
| 7 % | 8 % | 21 % | 27 % | 48 %, often only in the spelling |

The others weren't measured: `ar` Arabic, `bg` Bulgarian, `cs` Czech, `da` Danish, `el` Greek, `et` Estonian, `fi` Finnish,
`fr` French, `hr` Croatian, `hu` Hungarian, `id` Indonesian, `it` Italian, `ja` Japanese, `ko` Korean, `lt` Lithuanian,
`lv` Latvian, `nl` Dutch, `pl` Polish, `pt` Portuguese, `ro` Romanian, `ru` Russian, `sk` Slovak, `sl` Slovenian,
`sv` Swedish, `tr` Turkish, `uk` Ukrainian, `vi` Vietnamese. The measured ones are `en`, `es`, `de`, `hi` and `ne`.
She reads Nepali aloud with a Hindi pronunciation.

## And when there is nothing to do

<p align="center">
  <img src="docs/images/poses.webp" alt="Petted, carried, dancing to music, reading, drinking tea, at a tiny laptop, annoyed and asleep">
</p>

| Do this | She does this |
|---|---|
| Click her head | hops happily |
| Stroke her head with the pointer, without clicking | leans into it for as long as you go on |
| Click her several times quickly | gets annoyed |
| Drag her, let go or throw her | dangles, falls, lands |
| Shake her or throw her hard | is dizzy for a moment |
| Leave for 10 minutes, or lock the screen | nods off; wakes and waves when you return |
| Play music or a video | puts headphones on, listens, dances now and then |

In between she stretches, yawns, sees to her hair, rocks on her heels, or sits down and hums.
Sitting, she may take a book, a cup of tea or a tiny laptop. Once in a while she sneezes, or stumbles
on a stroll.

She doesn't ask for attention by herself. If you want her to, switch on "Ask for attention" in her settings: then she waves
when you have ignored her for an hour, and sulks until you pet her or play music.

In the morning she stretches and waves hello. At night she strolls less, sits more, yawns more, naps
sooner, and waves with her eyes half shut. Clicks beside her go to whatever is behind.

For the music she asks your media players (MPRIS) only whether they play, never what.

On a touchscreen, tap instead of clicking, drag her with a finger, and hold still on her for the menu.

## Install

**Ready-made:** if there is an archive on the releases page, unpack it and run `./install.sh` in its folder. It
is for 64-bit Intel and AMD computers with libxkbcommon and glibc 2.35 or newer (Debian 12, Ubuntu 22.04,
Fedora 36). To update her, do the same with a newer archive.

**From source:** you need Rust 1.90 or newer and libxkbcommon with its development files (`libxkbcommon-dev` on Debian and
Ubuntu, `libxkbcommon-devel` on Fedora; on Arch they come with `libxkbcommon`). In this folder:

```sh
tools/release.sh
install -Dm755 target/release/sidekick ~/.local/bin/sidekick
mkdir -p ~/.local/share/sidekick/assets
cp -r assets/unity-chan ~/.local/share/sidekick/assets/
mkdir -p ~/.local/share/applications
sed "s#^Exec=.*#Exec=$HOME/.local/bin/sidekick#" packaging/sidekick.desktop > ~/.local/share/applications/sidekick.desktop
for size in 48 128 256; do
  install -Dm644 packaging/icons/sidekick-$size.png ~/.local/share/icons/hicolor/${size}x$size/apps/sidekick.png
done
```

Then start her from your app menu, or run `~/.local/bin/sidekick`.

**Start at login:** on most desktops this is enough:

```sh
mkdir -p ~/.config/autostart
cp ~/.local/share/applications/sidekick.desktop ~/.config/autostart/
```

Window managers that ignore that folder have their own way, for example `exec ~/.local/bin/sidekick` in
sway and i3. Use only one of the two.

**Update from source:** `git pull`, repeat the commands above, then `sidekick quit` and start her again. Don't leave out
the pictures: new things she does need new ones.

**Remove:** delete those files (also the one in `~/.config/autostart`, and `sidekick.png` in the folders of
`~/.local/share/icons/hicolor`), `~/.local/share/sidekick` and `~/.local/state/sidekick`.

## Settings

All optional, in `~/.config/sidekick/config.toml`:

```toml
height = 160             # 96 to 320
activity = "normal"      # calm, normal or lively
nap_after_seconds = 600
hide_minutes = 60        # 0: until you call her back
night = "22:00-07:00"    # quieter hours, or "off"
agent_after_seconds = 30
font = "Google Sans"     # for bubble and menu; the system's own if it isn't installed
music = true             # listen along when a media player plays
music_ignore = []        # players that don't count, such as ["firefox"]
break_minutes = 90       # at it for so long, she suggests a break; 0: never
attention_minutes = 0    # without a click for so long, she asks for attention; 0: never
battery = true           # warn at 20 % and 10 %
disk = true              # warn when a disk is nearly full
github = false           # tell when a workflow run of yours failed; see Warnings above
chat = false             # talk to her through OpenCode; see Talk to her above
chat_model = ""          # such as "opencode/some-model"; empty: OpenCode's own choice
voice = false            # listen and speak; see Talk aloud above
voice_name = 1           # 1 to 5
voice_pitch = 0.0        # half tones higher, -6 to 6
voice_replies = "spoken" # read answers aloud: spoken (questions), always or never
voice_language = "en"    # what she listens to and speaks; see Talk aloud above
pack = "/path/to/another/character"
```

Her menu can change `height`, and under Settings `activity`, `music`, whether she suggests breaks and asks for
attention, and `voice_replies`. What you choose there is remembered in `~/.local/state/sidekick`, and counts until you change the
same setting here.

`sidekick --help` lists the command line options.

## Where she runs

She uses the Wayland layer-shell protocol where the desktop offers it, otherwise X11.

| Desktop | Tested |
|---|---|
| niri | on a real computer: walking, sitting, dragging, throwing, hiding |
| sway, labwc, KDE's KWin | in a container |
| GNOME's Mutter, through XWayland | in a container; not the full GNOME Shell |
| X11 with openbox, with and without picom | in a container |

Other desktops with layer-shell, such as Hyprland and COSMIC, should work but haven't been tried.

Known limits:

- **GNOME:** she can't tell whether you are typing, so she naps 10 minutes after you last touched her.
  She may also stay on top of fullscreen Wayland apps; right-click to hide her.
- **Touchscreens and input methods** were tried only with pretended ones, on KWin and sway.
- A Wayland desktop with neither layer-shell nor XWayland can't show her.
- Several real monitors haven't been tested.

## Your own character

A character is a folder with a `pack.json` and one picture sheet per animation. The format is in
[docs/CONTRACT.md](docs/CONTRACT.md). `sidekick --check FOLDER` tells you what's wrong with one, and
`sidekick --pack FOLDER` runs it. Only share characters you have permission to use.

## Working on her

```sh
cargo test                                      # the program itself
node --test tools/opencode-plugin.test.mjs      # the OpenCode plugin
tools/test_hook.py                              # hooks stay silent and quick; needs a release build
tools/desktops/run.sh all                       # real desktops in Podman containers
tools/readme_pictures.sh                        # makes the pictures on this page again
tools/icon.sh                                   # and her icon
```

`tools/package.sh` makes the archive of a release in `work/package`, inside a Debian 12 container. For a new
version, change it in `Cargo.toml`, build once so that `Cargo.lock` follows, commit, then push a tag such as
`v0.1.0`: GitHub makes a draft release with the archive, to be published by hand.

GitHub runs the first three on every push, with a check of the formatting and of both character folders.

[docs/CONTRACT.md](docs/CONTRACT.md) describes how she behaves and how the parts fit together,
[tools/desktops/README.md](tools/desktops/README.md) the test desktops. `tools/heavy.sh COMMAND` runs a build
or test with a memory limit, one at a time, for computers with little memory.

## Licences

- **Code:** MIT, see [LICENSE](LICENSE).
- **What `sidekick voice install` downloads** isn't part of her: sherpa-onnx and Omnilingual ASR (Apache 2.0),
  Moonshine and Silero VAD (MIT), and Supertonic 3 (OpenRAIL-M, which forbids harmful uses). Their licences are kept
  beside them.
- **Unity-chan's pictures** (`assets/unity-chan`, her icon in `packaging/icons`, and those on this page in `docs/images`): the Unity-chan License 3.0, in
  [assets/unity-chan/License](assets/unity-chan/License). If you pass them on, keep that folder and the
  line `© Unity Technologies Japan/UCL`. **They must not be used as training data or input for AI image
  generation.**
- The pictures were rendered in Blender from the official SD Unity-chan 3D model, which isn't included.
  [tools/avatar/SOURCES.md](tools/avatar/SOURCES.md) says where to get it and how to rebuild them.
