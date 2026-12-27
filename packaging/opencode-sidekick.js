// Lets Sidekick say when OpenCode needs you, and when a long turn is done.
//
// For OpenCode 2. Put this file into ~/.config/opencode/plugins/ and restart OpenCode
// (`opencode service restart`). Without the `sidekick` program it does nothing.
//
// It passes on what happened, the session's id and its folder, never what was typed, answered or
// run. It must not get in OpenCode's way: nothing here is waited for, thrown or printed.

import { spawn } from "node:child_process"
import { accessSync, constants, statSync } from "node:fs"
import { homedir } from "node:os"
import { delimiter, isAbsolute, join } from "node:path"

// Whoever answers at once is watching anyway.
const PATIENCE = 5000
const MOST_SESSIONS = 500
const EVENTS = [
  "session.created",
  "session.deleted",
  "session.execution.started",
  "session.execution.succeeded",
  "session.execution.failed",
  "session.execution.interrupted",
  "permission.asked",
  "permission.replied",
  "form.created",
  "form.replied",
  "form.cancelled",
]

function findSidekick() {
  const folders = (process.env.PATH ?? "").split(delimiter).filter(isAbsolute)
  for (const folder of [...folders, join(homedir(), ".local/bin")]) {
    const file = join(folder, "sidekick")
    try {
      accessSync(file, constants.X_OK)
      if (statSync(file).isFile()) return file
    } catch {}
  }
}

// Resolves when the program has ended, or after a second.
function run(sidekick, message) {
  return new Promise((resolve) => {
    setTimeout(resolve, 1000).unref?.()
    try {
      const child = spawn(sidekick, ["hook", "opencode"], {
        cwd: "/",
        detached: true,
        stdio: ["pipe", "ignore", "ignore"],
      })
      child.on("error", resolve)
      child.on("exit", resolve)
      child.stdin.on("error", () => {})
      child.stdin.end(JSON.stringify(message))
      child.unref()
    } catch {
      resolve()
    }
  })
}

class Watcher {
  sessions = new Map()
  // One program at a time, so that the news arrive in order.
  sending = Promise.resolve()

  constructor(sidekick) {
    this.sidekick = sidekick
  }

  async follow(ctx, signal) {
    while (!signal.aborted) {
      try {
        for await (const event of ctx.event.subscribe({ types: EVENTS, signal })) {
          await this.handle(ctx, event).catch(() => {})
        }
      } catch {}
      // The events have stopped, but nobody has stopped us: try again in a while.
      if (!signal.aborted) await new Promise((resolve) => setTimeout(resolve, 5000).unref?.())
    }
  }

  send(event, id, session) {
    const message = { event, session: id, folder: session.folder }
    this.sending = this.sending.then(() => run(this.sidekick, message))
  }

  remember(id, parent, folder) {
    const session = { parent, folder: folder ?? "", running: false, questions: new Set() }
    this.sessions.set(id, session)
    if (this.sessions.size > MOST_SESSIONS) {
      for (const [old, { running, questions }] of this.sessions) {
        if (old === id || running || questions.size > 0) continue
        this.sessions.delete(old)
        break
      }
    }
    return session
  }

  // A session may be older than this plugin.
  async session(ctx, id) {
    const known = this.sessions.get(id)
    if (known) return known
    const late = new Promise((resolve) => setTimeout(resolve, 2000).unref?.())
    const info = await Promise.race([ctx.session.get({ sessionID: id }).catch(() => {}), late])
    return this.remember(id, info?.parentID, info?.location?.directory)
  }

  async handle(ctx, { type, data }) {
    switch (type) {
      case "session.created":
        this.remember(data.sessionID, data.parentID, data.location?.directory)
        return
      case "session.deleted": {
        const session = this.sessions.get(data.sessionID)
        if (!session) return
        this.settle(data.sessionID, session)
        this.sessions.delete(data.sessionID)
        if (!session.parent) this.send("end", data.sessionID, session)
        return
      }
      case "session.execution.started": {
        const session = await this.session(ctx, data.sessionID)
        session.running = true
        if (!session.parent) this.send("start", data.sessionID, session)
        return
      }
      case "session.execution.succeeded":
      case "session.execution.failed":
      case "session.execution.interrupted": {
        const session = await this.session(ctx, data.sessionID)
        session.running = false
        this.settle(data.sessionID, session)
        if (session.parent) return
        if (type.endsWith("interrupted")) this.send("stopped", data.sessionID, session)
        else if (type.endsWith("failed")) this.send("failed", data.sessionID, session)
        // Subagents still at work will wake it up again: only then is it done.
        else if (!this.hasSubagents(data.sessionID)) this.send("done", data.sessionID, session)
        return
      }
      case "permission.asked":
        return this.ask(ctx, data.sessionID, data.id, "needs")
      case "form.created":
        return this.ask(ctx, data.form.sessionID, data.form.id, "waits")
      case "permission.replied":
        return this.answered(data.sessionID, data.requestID)
      case "form.replied":
      case "form.cancelled":
        return this.answered(data.sessionID, data.id)
    }
  }

  hasSubagents(id) {
    for (const session of this.sessions.values()) {
      if (!session.running) continue
      let parent = session.parent
      for (let depth = 0; parent && depth < 10; depth++) {
        if (parent === id) return true
        parent = this.sessions.get(parent)?.parent
      }
    }
    return false
  }

  // Subagents ask too, and only the user can answer them.
  async ask(ctx, id, question, event) {
    const session = await this.session(ctx, id)
    session.questions.add(question)
    if (session.timer || session.told) return
    session.timer = setTimeout(() => {
      session.timer = undefined
      session.told = true
      this.send(event, id, session)
    }, PATIENCE)
    session.timer.unref?.()
  }

  answered(id, question) {
    const session = this.sessions.get(id)
    if (!session?.questions.delete(question) || session.questions.size > 0) return
    this.settle(id, session)
  }

  settle(id, session) {
    session.questions.clear()
    clearTimeout(session.timer)
    session.timer = undefined
    if (session.told) this.send("answered", id, session)
    session.told = false
  }

  // OpenCode ends: nobody can answer any more.
  leave() {
    for (const [id, session] of this.sessions) {
      clearTimeout(session.timer)
      if (session.told) run(this.sidekick, { event: "end", session: id, folder: session.folder })
    }
  }
}

// OpenCode loads this once for every folder it works in, and each time tells it about all
// sessions. One of them is enough; the others stand by.
const SHARED = Symbol.for("sidekick.opencode")

function follow(shared) {
  const [ctx] = shared.waiting
  shared.current = ctx
  shared.stop = new AbortController()
  if (ctx) void shared.watcher.follow(ctx, shared.stop.signal)
}

export default {
  id: "sidekick",
  setup(ctx) {
    try {
      const sidekick = findSidekick()
      if (!sidekick) return
      const shared = (globalThis[SHARED] ??= { waiting: new Set(), watcher: new Watcher(sidekick) })
      shared.waiting.add(ctx)
      if (!shared.current) follow(shared)
      return () => {
        shared.waiting.delete(ctx)
        if (shared.current !== ctx) return
        shared.stop.abort()
        follow(shared)
        if (shared.current) return
        shared.watcher.leave()
        delete globalThis[SHARED]
      }
    } catch {}
  },
}
