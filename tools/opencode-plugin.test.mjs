// Tests packaging/opencode-sidekick.js with a pretended OpenCode and a pretended sidekick:
//   node --test tools/opencode-plugin.test.mjs
import assert from "node:assert/strict"
import { chmodSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { after, test } from "node:test"

const { default: plugin } = await import("../packaging/opencode-sidekick.js")
const dir = mkdtempSync(join(tmpdir(), "sidekick-plugin-"))
const log = join(dir, "log")
after(() => rmSync(dir, { recursive: true }))

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))
const lines = () => (existsSync(log) ? readFileSync(log, "utf8").trim().split("\n") : [])

function program(script) {
  const file = join(dir, "sidekick")
  writeFileSync(file, `#!/bin/sh\n${script}\n`)
  chmodSync(file, 0o755)
  rmSync(log, { force: true })
  process.env.PATH = dir + ":/usr/bin:/bin"
}
const GOOD = `text=$(cat); printf '%s %s\\n' "$*" "$text" >> '${log}'; echo noise; echo noise >&2`

// One stream of events for each copy of the plugin, as in OpenCode.
class OpenCode {
  streams = []
  sessions = { ses_old: { id: "ses_old", title: "secret", location: { directory: "/home/me/old" } } }

  load(directory) {
    const opencode = this
    const ctx = {
      location: { directory },
      event: {
        async *subscribe({ types, signal }) {
          const queue = []
          let wake = () => {}
          const stream = { types, push: (event) => (queue.push(event), wake()) }
          opencode.streams.push(stream)
          signal.addEventListener("abort", () => wake())
          while (!signal.aborted) {
            if (queue.length) yield queue.shift()
            else await new Promise((resolve) => (wake = resolve))
          }
          opencode.streams.splice(opencode.streams.indexOf(stream), 1)
        },
      },
      session: {
        async get({ sessionID }) {
          const info = opencode.sessions[sessionID]
          if (!info) throw new Error("no such session")
          return info
        },
      },
    }
    return plugin.setup(ctx)
  }

  tell(type, data) {
    for (const stream of this.streams) if (stream.types.includes(type)) stream.push({ type, data })
  }
}

const said = (event, session, folder) =>
  `hook opencode {"event":"${event}","session":"${session}","folder":"${folder}"}`

test("turns, questions and subagents", async () => {
  program(GOOD)
  const opencode = new OpenCode()
  const unload = [opencode.load("/home/me/proj"), opencode.load("/home/me/other")]
  assert.equal(opencode.streams.length, 1, "only one copy listens")

  const location = { directory: "/home/me/proj" }
  opencode.tell("session.created", { sessionID: "ses_a", location, title: "secret" })
  opencode.tell("session.created", { sessionID: "ses_b", parentID: "ses_a", location })
  opencode.tell("session.execution.started", { sessionID: "ses_a" })
  opencode.tell("session.execution.started", { sessionID: "ses_b" })
  // Quickly answered: not a word.
  opencode.tell("permission.asked", { sessionID: "ses_a", id: "per_1", resources: ["secret"] })
  opencode.tell("permission.replied", { sessionID: "ses_a", requestID: "per_1", reply: "once" })
  // The subagent is still at work when its parent pauses.
  opencode.tell("session.execution.succeeded", { sessionID: "ses_a" })
  // Two questions at once from the subagent, and one from a session older than the plugin.
  opencode.tell("permission.asked", { sessionID: "ses_b", id: "per_2" })
  opencode.tell("permission.asked", { sessionID: "ses_b", id: "per_3" })
  opencode.tell("form.created", { form: { sessionID: "ses_old", id: "frm_1", title: "secret" } })
  opencode.tell("form.created", { form: { sessionID: "global", id: "frm_2", title: "secret" } })
  await sleep(5500)
  const start = [said("start", "ses_a", "/home/me/proj")]
  const asked = [
    said("needs", "ses_b", "/home/me/proj"),
    said("waits", "ses_old", "/home/me/old"),
    said("waits", "global", ""),
  ]
  assert.deepEqual(lines(), [...start, ...asked])

  opencode.tell("permission.replied", { sessionID: "ses_b", requestID: "per_2" })
  opencode.tell("form.cancelled", { sessionID: "ses_old", id: "frm_1" })
  await sleep(200)
  opencode.tell("permission.replied", { sessionID: "ses_b", requestID: "per_3" })
  opencode.tell("session.execution.succeeded", { sessionID: "ses_b" })
  opencode.tell("session.execution.started", { sessionID: "ses_a" })
  opencode.tell("session.execution.succeeded", { sessionID: "ses_a" })
  opencode.tell("session.execution.started", { sessionID: "ses_old" })
  opencode.tell("session.execution.failed", { sessionID: "ses_old", error: { message: "secret" } })
  await sleep(500)
  // The other copy takes over.
  unload[0]()
  await sleep(50)
  assert.equal(opencode.streams.length, 1)
  opencode.tell("session.execution.interrupted", { sessionID: "ses_a", reason: "user" })
  opencode.tell("session.deleted", { sessionID: "ses_a" })
  opencode.tell("session.deleted", { sessionID: "ses_unknown" })
  await sleep(500)
  assert.deepEqual(lines().slice(4), [
    said("answered", "ses_old", "/home/me/old"),
    said("answered", "ses_b", "/home/me/proj"),
    said("start", "ses_a", "/home/me/proj"),
    said("done", "ses_a", "/home/me/proj"),
    said("start", "ses_old", "/home/me/old"),
    said("failed", "ses_old", "/home/me/old"),
    said("stopped", "ses_a", "/home/me/proj"),
    said("end", "ses_a", "/home/me/proj"),
  ])
  unload[1]()
  await sleep(200)
  assert.equal(opencode.streams.length, 0)
  // The question of "global" was still open.
  assert.deepEqual(lines().slice(12), [said("end", "global", "")])
})

test("broken programs and strange events do no harm", async () => {
  const opencode = new OpenCode()
  for (const script of ["exit 3", "kill -9 $$", "exec sleep 5", "exec <&-; sleep 0.1"]) {
    program(script)
    const unload = opencode.load("/home/me/proj")
    const start = performance.now()
    for (const type of opencode.streams[0].types) opencode.tell(type, {})
    for (const type of opencode.streams[0].types) opencode.tell(type, undefined)
    opencode.tell("session.execution.started", { sessionID: "ses_old" })
    opencode.tell("session.execution.succeeded", { sessionID: "ses_old" })
    await sleep(300)
    unload()
    assert.ok(performance.now() - start < 400)
    await sleep(50)
  }
  rmSync(join(dir, "sidekick"))
  assert.equal(opencode.streams.length, 0)
})

test("without sidekick it does nothing", () => {
  process.env.PATH = "/nowhere:relative"
  process.env.HOME = dir
  const opencode = new OpenCode()
  assert.equal(opencode.load("/home/me/proj"), undefined)
  assert.equal(opencode.streams.length, 0)
})
