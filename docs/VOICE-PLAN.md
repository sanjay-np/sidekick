# Talking aloud: plan

Built on 2026-12-27.

Speak to her instead of typing, and hear her answer. Everything runs on this computer; only the written question goes to
the chat model, as when it is typed.

## Measured on the laptop (Ryzen 7 7730U, 4 threads, 2026-12-27)

| Part | Chosen | Size | Speed | Why |
|---|---|---|---|---|
| Listening | Moonshine base, English | 107 MB | 0.02 of real time | 5 of 103 words wrong on generated questions, 6 with noise; MIT |
| Speaking | Supertonic 3, 8 steps | 123 MB | 0.21 of real time | reads numbers; ten voices, five of them female |
| Pauses | Silero VAD | 1 MB | | |
| Runtime | sherpa-onnx 2.0.4, shared library | 43 MB | | one library for all three; Apache-2.0 |

Turned down: Kokoro (1.1 to 1.5 of real time, drops numbers), Kitten (0.6, drops numbers), Parakeet 110M (as good as
Moonshine, no better), Parakeet Redux (4 times slower, no better). OpenCode's own voice models need paid keys.
Generated speech is easier than people: real mistakes will be more. Neither model knows Nepali.

## Other languages (2026-12-30)

`voice_language` chooses one of the 31 languages of Supertonic 3, or Nepali, which it reads as Hindi. English keeps
Moonshine. For all others she listens with Omnilingual ASR (300M, CTC, int8, by Meta; Apache-2.0): 292 MB to download, 366 MB
installed, 0.11 to 0.17 of real time. Measured with 20 recordings of real people for each language, from the development set
of Google's FLEURS:

| | Words wrong | Letters wrong |
|---|---|---|
| English, Moonshine | 7 % | 4 % |
| English, Omnilingual | 13 % | 4 % |
| Spanish | 8 % | 2 % |
| German | 21 % | 4 % |
| Hindi | 27 % | 10 % |
| Nepali | 48 % | 13 % |

It writes no punctuation. It can't be told the language, and takes short questions for another one now and then: of 163
pieces of 1.5 to 4 seconds in Nepali and Hindi, 30 came out in wrong letters. So she looks at the letters and hears the same sound
again at 0.95, 1.2 and 0.8 of the speed until they fit, which left 9. If they never do, she heard nothing.
Moonshine has models for six more languages, but only for non-commercial use.
Supertonic's weights are under OpenRAIL-M (it forbids harmful uses), so they are downloaded, never shipped with her.

## How it works

- **Helper:** `sidekick --voice-worker`, a child process that opens the library at run time. A crash there doesn't take her
  along, and its 350 MB (listening) and 250 MB (speaking) are given back after two quiet minutes. She builds and runs
  without any of it.
- **Setup:** `sidekick voice install` (286 MB) fetches the four files from their official release pages, with their checksums built in,
  into `$XDG_DATA_HOME/sidekick/voice`. `sidekick voice remove` deletes them.
- **Microphone:** open only from the moment the user asks until the pause after speaking, never else, and the box shows it all
  the time. Sound stays in memory. No wake word: that needs a microphone that is always open.
- **Talking:** `sidekick talk` (a key), or the microphone in the chat box. She listens, a pause of 1.2 seconds or the same key
  sends, Escape cancels. 20 seconds of silence close the microphone, and one minute is the longest question.
- **Answering:** she reads answers aloud to questions that were spoken, sentence by sentence while they come. `voice_replies`:
  "spoken", "always" or "never". Talking to her, Escape or closing the box stops her voice.
- **Settings:** `voice = false`, `voice_name = 1` (1 to 5), `voice_pitch = 0.0` (half tones), `voice_replies = "spoken"`,
  `voice_language = "en"`.
- **Sound:** through `pw-record` and `pw-play`, else `parec` and `pacat`: no sound library in her.

## Worker protocol: JSON lines

To it: `{"do":"listen"}`, `{"do":"finish"}` (send what was said), `{"do":"cancel"}`, `{"do":"say","text":"…"}` (queued),
`{"do":"hush"}` (stop speaking, empty the queue). It ends when its input closes.

From it: `{"is":"listening"}` once the microphone is really open, `{"is":"level","level":0.4}` at most 10 times a second
while it is, `{"is":"thinking"}` after the microphone closed, `{"is":"heard","text":"…"}` (empty if nothing was said),
`{"is":"speaking","on":true}`, `{"is":"failed","why":"…"}`. What is said never goes into a log.

Later: a wake word, quieter music while she listens.
