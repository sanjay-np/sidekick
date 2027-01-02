#!/usr/bin/env python3
"""Checks that `sidekick hook ...` is silent, successful and quick, whatever happens to it.

    tools/test_hook.py [target/release/sidekick]

Agents read what their hooks print and can be stopped by hooks that fail, so this is a promise.
Nothing here reaches a running Sidekick: every run gets a runtime folder of its own.
"""
import json, os, socket, subprocess, sys, tempfile, threading, time

BINARY = os.path.abspath(sys.argv[1] if len(sys.argv) > 1 else "target/release/sidekick")
LIMIT = 0.2
CLAUDE = {"session_id": "s1", "cwd": "/home/me/project", "hook_event_name": "Stop",
          "last_assistant_message": "SECRET", "transcript_path": "/SECRET"}
GOOD = json.dumps(CLAUDE).encode()
PLUGIN = b'{"event":"start","session":"ses_1","folder":"/home/me/project"}'
failed = 0


def check(name, agent="claude", stdin=GOOD, close=True, runtime=None, env=(), closed=()):
    """Runs the hook once. `close` is False if the agent forgets to close the pipe."""
    global failed
    env = {"PATH": "/usr/bin", "XDG_RUNTIME_DIR": runtime or "/nonexistent", **dict(env)}

    def shut():
        for number in closed:
            os.close(number)

    start = time.monotonic()
    run = subprocess.Popen([BINARY, "hook", agent], env=env, stdin=subprocess.PIPE,
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE, preexec_fn=shut)

    def feed():
        try:
            run.stdin.write(stdin)
            run.stdin.flush()
            if close:
                run.stdin.close()
        except OSError:
            pass

    threading.Thread(target=feed, daemon=True).start()
    # Not wait(5): with a timeout, Python looks only every 50 ms.
    watchdog = threading.Timer(5, run.kill)
    watchdog.start()
    code = run.wait()
    took = time.monotonic() - start
    watchdog.cancel()
    noise = run.stdout.read() + run.stderr.read()
    try:
        run.stdin.close()
    except OSError:
        pass
    good = code == 0 and not noise and took < LIMIT
    failed += not good
    print(f"{'ok  ' if good else 'BAD '} {took * 1000:4.0f} ms  exit {code}  {name}  {noise[:200]!r}")


with tempfile.TemporaryDirectory() as folder:
    os.chmod(folder, 0o700)
    path = f"{folder}/sidekick-{os.getuid()}-a.sock"
    for agent, text in (("claude", GOOD), ("codex", GOOD), ("opencode", PLUGIN)):
        check(f"{agent}: nobody there", agent, text)
        check(f"{agent}: stdin stays open", agent, text, close=False)
        check(f"{agent}: stdin silent and open", agent, b"", close=False)
        check(f"{agent}: half a line, open", agent, text[:20], close=False)
        check(f"{agent}: empty stdin", agent, b"")
        check(f"{agent}: nonsense", agent, b"\xff\x00{{{]]")
        check(f"{agent}: wrong types", agent, b'{"event":5,"session_id":[],"hook_event_name":{}}')
        check(f"{agent}: very deep", agent, b'{"x":' + b"[" * 1_000_000)
    check("no stdin at all", closed=[0])
    check("no stdin, stdout or stderr", closed=[0, 1, 2])
    batch = {**CLAUDE, "hook_event_name": "PostToolBatch", "tool_calls": [{"x": "y" * 30_000_000}]}
    check("30 MB of tool results", stdin=json.dumps(batch).encode())
    check("a runtime folder open to others", runtime="/tmp")

    server = socket.socket(socket.AF_UNIX)
    server.bind(path)
    server.listen(100)
    check("she hangs", runtime=folder)
    check("she hangs, stdin stays open", runtime=folder, close=False)
    connection, _ = server.accept()
    connection.settimeout(1)
    line = connection.recv(9999)
    print("     sent:", line.decode().strip())
    failed += b"SECRET" in line or b"/home" in line or not line.endswith(b"\n")
    server.close()
    os.remove(path)

    server = socket.socket(socket.AF_UNIX)
    server.bind(path)
    server.listen(0)
    waiting = []
    for _ in range(4):
        client = socket.socket(socket.AF_UNIX)
        client.setblocking(False)
        waiting.append((client, client.connect_ex(path)))
    check("she hangs and the queue is full", runtime=folder)

print("all good" if not failed else f"{failed} failed")
sys.exit(bool(failed))
