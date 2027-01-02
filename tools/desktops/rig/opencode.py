"""A pretended OpenCode server for the chat checks: it answers without any model.

It writes where it is and its password to the file OpenCode uses, and one JSON line per request to stdout."""
import base64, itertools, json, queue, sys, threading, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ANSWER = ["You asked", ": ", "%s\n", "This answer has no model behind it."]
# In pieces, as a model writes it: an order to herself, which the user never sees.
ORDER = ["Sure!\n@rem", "ind 4s drink", " tea\n"]
LONG = [f"line {i}\n" for i in range(60)]
listeners, sessions, numbers = [], {}, itertools.count(1)


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *_):
        pass

    def reply(self, body, status=200):
        body = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def handle_all(self):
        body = json.loads(self.rfile.read(int(self.headers.get("Content-Length") or 0)) or b"{}")
        path = self.path.split("?")[0]
        print(json.dumps({"event": "request", "what": f"{self.command} {path}", "body": body}), flush=True)
        if self.headers["Authorization"] != "Basic " + base64.b64encode(b"opencode:rig").decode():
            return self.reply({}, 401)
        parts = path.strip("/").split("/")
        if parts == ["api", "event"]:
            return self.events()
        if (self.command, parts) == ("POST", ["api", "session"]):
            body |= {"id": f"ses_{len(sessions) + 1}", "time": {"created": 1, "updated": 1}}
            sessions[body["id"]] = body
            return self.reply({"data": body})
        if parts[:2] == ["api", "session"] and len(parts) > 2 and parts[2] in sessions:
            if parts[3:] == ["prompt"]:
                question = f"msg_{next(numbers)}"
                threading.Thread(target=answer, args=(parts[2], question, body["text"]), daemon=True).start()
                return self.reply({"data": {"id": question}})
            elif not parts[3:]:
                return self.reply({"data": sessions[parts[2]]})
        elif parts != ["api", "session", "active"]:
            return self.reply({}, 404)
        self.reply({"data": {}})

    do_GET = do_POST = do_DELETE = handle_all

    def events(self):
        self.send_response(200)
        self.send_header("Transfer-Encoding", "chunked")
        self.end_headers()
        mine = queue.Queue()
        listeners.append(mine)
        event = {"type": "server.connected", "data": {}}
        try:
            while True:
                text = f"data: {json.dumps(event)}\n\n".encode()
                self.wfile.write(b"%x\r\n%s\r\n" % (len(text), text))
                event = mine.get()
        except OSError:
            listeners.remove(mine)


def answer(session, question, text):
    def tell(kind, **data):
        for listener in list(listeners):
            listener.put({"type": f"session.{kind}", "data": {"sessionID": session, **data}})
    tell("inbox.delivered", inboxID=question)
    time.sleep(3 if "slow" in text else 0.8)
    tell("text.started")
    asked = text.split("]\n\n", 1)[-1]
    for piece in LONG if "long" in asked else ORDER if "of my tea" in asked else ANSWER:
        tell("text.delta", delta=piece.replace("%s", asked))
        time.sleep(0.02)
    tell("execution.succeeded")


server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
note = Path(sys.argv[1])
note.parent.mkdir(parents=True, exist_ok=True)
note.write_text(json.dumps({"url": f"http://127.0.0.1:{server.server_port}", "password": "rig"}))
server.serve_forever()
