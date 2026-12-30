"""The inside of try.sh: talks to `/sidekick --voice-worker` and checks what comes of it."""
import difflib, json, os, queue, re, signal, subprocess, sys, threading, time, unicodedata, wave

OUT = os.environ["STAND_INS"]
LONG = "--long" in sys.argv
failed = 0


def check(good, what):
    global failed
    failed += not good
    print(f"{'ok  ' if good else 'BAD '} {what}", flush=True)


class Helper:
    def __init__(self, *args):
        self.process = subprocess.Popen(["/sidekick", "--voice-worker", *args],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=open(f"{OUT}/stderr", "ab"))
        self.news = queue.Queue()
        self.levels = []
        threading.Thread(target=self.read, daemon=True).start()

    def read(self):
        for line in self.process.stdout:
            news = json.loads(line)
            now = time.monotonic()
            if news["is"] == "level":
                self.levels.append((now, news["level"]))
            else:
                self.news.put((now, news))

    def do(self, what, **more):
        self.process.stdin.write(json.dumps({"do": what, **more}).encode() + b"\n")
        self.process.stdin.flush()
        return time.monotonic()

    def wait(self, what, limit=30, **more):
        """The next news has to be this one. Returns when it came, and the news."""
        when, news = self.news.get(timeout=limit)
        if news["is"] != what or any(news[key] != value for key, value in more.items()):
            raise SystemExit(f"BAD  expected {what} {more}, got {news}")
        return when, news

    def memory(self):
        text = open(f"/proc/{self.process.pid}/status").read()
        return "/".join(str(int(re.search(rf"^{key}:\s+(\d+)", text, re.M)[1]) // 1024)
                        for key in ("VmRSS", "RssAnon")) + " MB"

    def cpu(self):
        parts = open(f"/proc/{self.process.pid}/stat").read().rsplit(")", 1)[1].split()
        return (int(parts[11]) + int(parts[12])) / os.sysconf("SC_CLK_TCK")

    def idle(self, seconds):
        try:
            when, news = self.news.get(timeout=seconds)
            check(False, f"unexpected: {news}")
        except queue.Empty:
            pass


def notes(what):
    lines = [line.split() for line in open(f"{OUT}/log")]
    return [(float(line[1]), int(line[2])) for line in lines if line[0] == what]


def fresh():
    open(f"{OUT}/log", "w").close()


def runs(pid):
    try:
        return open(f"/proc/{pid}/stat").read().rsplit(")", 1)[1].split()[0] != "Z"
    except OSError:
        return False


def ends(pid, start):
    """Milliseconds from `start` until it is gone."""
    while runs(pid) and time.monotonic() < start + 5:
        time.sleep(0.001)
    return (time.monotonic() - start) * 1000


def to_microphone(before=1.0, after=0.0, source="speaker.raw", rate=None):
    """What was played becomes what will be heard: quieter, as a laptop's microphone is."""
    rate = rate or open(f"{OUT}/speaker.rate").read()
    run = subprocess.run(["ffmpeg", "-v", "error", "-f", "s16le", "-ar", rate, "-ac", "1", "-i",
        f"{OUT}/{source}", "-af", "volume=0.15", "-ar", "16000", "-f", "s16le", "-"],
        capture_output=True, check=True)
    sound = run.stdout
    # Its silent end is not a part of what was said.
    end = next(at for at in range(len(sound) - 2, 0, -2)
               if abs(int.from_bytes(sound[at:at + 2], "little", signed=True)) > 60)
    quiet = lambda seconds: bytes(int(seconds * 16000) * 2)
    with open(f"{OUT}/microphone.raw", "wb") as file:
        file.write(quiet(before) + sound[:end + 2] + quiet(after))
    return end / 32000


def words(text):
    # The model writes numbers one way or the other.
    text = text.lower().replace("-", " ").replace("twenty five", "25")
    return re.sub(r"[^a-z0-9 ]", "", text).split()


def save(name):
    with wave.open(f"{OUT}/{name}.wav", "wb") as file:
        file.setnchannels(1), file.setsampwidth(2)
        file.setframerate(int(open(f"{OUT}/speaker.rate").read()))
        file.writeframes(open(f"{OUT}/speaker.raw", "rb").read())


def silences():
    """The stretches of silence inside what was played, in seconds."""
    rate = int(open(f"{OUT}/speaker.rate").read())
    sound = memoryview(open(f"{OUT}/speaker.raw", "rb").read()).cast("h")
    block = rate // 100
    loud = [max(map(abs, sound[at:at + block])) > 300 for at in range(0, len(sound) - block, block)]
    runs, count = [], 0
    for one in loud:
        if one and count:
            runs.append(count / 100)
        count = 0 if one else count + 1
    return runs, count / 100


def say(helper, *texts):
    fresh()
    start = 0
    for text in texts:
        start = start or helper.do("say", text=text)
        if text != texts[0]:
            helper.do("say", text=text)
    helper.wait("speaking", on=True)
    helper.wait("speaking", 120, on=False)
    return notes("play-first")[0][0] - start


def main():
    for name in ("log", "stderr"):
        open(f"{OUT}/{name}", "w").close()
    helper = Helper("1", "0")
    time.sleep(0.3)
    print(f"memory (all / its own): just started {helper.memory()}")

    question = "What is the difference between a cat and a small dog?"
    cold = say(helper, question)
    print(f"say to first sound: {cold:.2f} s with loading the model")
    save("question")
    warm = say(helper, question)
    print(f"say to first sound: {warm:.2f} s when it is loaded, for {len(question)} letters")
    print(f"memory: after speaking {helper.memory()}")

    def listen(expected, helper):
        spoken = to_microphone()
        helper.levels.clear()
        fresh()
        start = helper.do("listen")
        opened, _ = helper.wait("listening")
        closed, _ = helper.wait("thinking")
        pid = notes("mic-open")[0][1]
        check(not runs(pid), "the microphone is closed when it says so")
        heard, news = helper.wait("heard")
        end = notes("mic-said")[0][0]
        check(words(news["text"]) == words(expected), f"heard: {news['text']!r}")
        print(f"end of speech to heard: {heard - end:.2f} s ({closed - end:.2f} until the microphone "
              f"closed), for {spoken:.1f} s of speech; opened after {opened - start:.2f} s")
        gaps = [b[0] - a[0] for a, b in zip(helper.levels, helper.levels[1:])]
        check(gaps and min(gaps) > 0.05 and len(helper.levels) / (closed - opened) <= 10.1,
              f"levels: {len(helper.levels) / (closed - opened):.1f} a second, up to "
              f"{max(level for _, level in helper.levels)}")

    listen(question, helper)
    print(f"memory: with both models {helper.memory()}")
    listen(question, helper)

    texts = ["Good morning!", "Yes.", "I have been thinking about your question for quite a while now.",
             "There are three things to do, and the first one takes 25 minutes.", "Shall we start?"]
    say(helper, *texts)
    save("answer")
    inside, tail = silences()
    check(not notes("play-dry"), "the player never ran dry")
    long = sorted((gap for gap in inside if gap > 0.15), reverse=True)
    check(long[0] < 0.9, f"silences inside five sentences: {long} s, at the end {tail} s")
    listen(" ".join(texts), helper)

    # Hush, in the middle of a sentence.
    fresh()
    helper.do("say", text=texts[2])
    helper.do("say", text=texts[3])
    helper.wait("speaking", on=True)
    time.sleep(0.7)
    pid = notes("play-open")[0][1]
    start = helper.do("hush")
    took = ends(pid, start)
    check(took < 100, f"hush: silent after {took:.0f} ms")
    helper.wait("speaking", on=False)
    helper.idle(1.5)
    check(len(notes("play-open")) == 1, "and it stays silent")

    # Listening while it speaks, then sending early.
    say(helper, question)
    to_microphone(before=0.3)
    fresh()
    helper.do("say", text=texts[2])
    helper.wait("speaking", on=True)
    time.sleep(0.3)
    helper.do("listen")
    helper.wait("speaking", on=False)
    helper.wait("listening")
    check(notes("play-open")[0][0] < notes("mic-open")[0][0] and not runs(notes("play-open")[0][1]),
          "it falls silent before it listens")
    while not notes("mic-said"):
        time.sleep(0.005)
    start = helper.do("finish")
    pid = notes("mic-open")[0][1]
    took = ends(pid, start)
    check(took < 100, f"finish: microphone closed after {took:.0f} ms")
    helper.wait("thinking")
    when, news = helper.wait("heard")
    check(words(news["text"]) == words(question), f"heard {when - start:.2f} s later: {news['text']!r}")

    # Cancel, and how much work an open microphone is.
    open(f"{OUT}/microphone.raw", "wb").close()
    fresh()
    helper.do("listen")
    helper.wait("listening")
    time.sleep(1)
    before = helper.cpu()
    time.sleep(8)
    print(f"processor while the microphone is open: {(helper.cpu() - before) / 8 * 100:.1f} % of one core")
    start = helper.do("cancel")
    took = ends(notes("mic-open")[0][1], start)
    check(took < 100, f"cancel: microphone closed after {took:.0f} ms")
    helper.idle(0.5)

    if LONG:
        fresh()
        helper.do("listen")
        start, _ = helper.wait("listening")
        closed, _ = helper.wait("thinking")
        _, news = helper.wait("heard")
        check(news["text"] == "" and 19.5 < closed - start < 20.5,
              f"silence closes the microphone after {closed - start:.1f} s")
        # Longer than the model was made for, with hardly a pause.
        many = [f"This is sentence number {name} of a very long question without any end." for name in
                "one two three four five six seven eight nine ten eleven twelve thirteen".split()]
        say(helper, *many)
        length = to_microphone(before=0.2)
        fresh()
        helper.do("listen")
        start, _ = helper.wait("listening")
        closed, _ = helper.wait("thinking", 90)
        done, news = helper.wait("heard", 60)
        count = sum(f"number {name}".split()[1] in words(news["text"]) or str(at + 1) in words(news["text"])
                    for at, name in enumerate("one two three four five six seven eight nine ten eleven twelve".split()))
        print(f"     {length:.0f} s of speech, closed after {closed - start:.1f} s, read in {done - closed:.1f} s")
        check(closed - start < 61 and count >= 11, f"{count} of 12 sentences were heard")

    # Whatever happens to it, the microphone closes.
    fresh()
    helper.do("listen")
    helper.wait("listening")
    pid = notes("mic-open")[0][1]
    start = time.monotonic()
    helper.process.stdin.close()
    took = ends(pid, start)
    code = helper.process.wait(5)
    check(took < 100 and code == 0, f"its input closes: microphone closed after {took:.0f} ms, exit {code}")
    for name in ("SIGKILL", "SIGTERM", "SIGABRT"):
        helper = Helper("1", "0")
        fresh()
        helper.do("listen")
        helper.wait("listening")
        pid = notes("mic-open")[0][1]
        start = time.monotonic()
        helper.process.send_signal(getattr(signal, name))
        took = ends(pid, start)
        helper.process.wait()
        check(took < 100, f"{name}: microphone closed after {took:.0f} ms")

    # Only listening; and the other voices, higher.
    helper = Helper("1", "0")
    subprocess.run(["cp", f"{OUT}/question.wav", f"{OUT}/speaker.wav"], check=True)
    with wave.open(f"{OUT}/question.wav") as file:
        open(f"{OUT}/speaker.raw", "wb").write(file.readframes(file.getnframes()))
        open(f"{OUT}/speaker.rate", "w").write(str(file.getframerate()))
    listen(question, helper)
    print(f"memory: after listening alone {helper.memory()}")
    helper.process.stdin.close()
    lengths = []
    for voice, pitch in (("1", "0"), ("1", "3"), ("2", "0"), ("3", "0"), ("4", "0"), ("5", "0")):
        helper = Helper(voice, pitch)
        say(helper, question)
        save(f"voice-{voice}{'-higher' if pitch != '0' else ''}")
        lengths.append(os.path.getsize(f"{OUT}/speaker.raw") / 2 / int(open(f"{OUT}/speaker.rate").read()))
        spoken = to_microphone()
        fresh()
        helper.do("listen")
        for what in ("listening", "thinking"):
            helper.wait(what)
        _, news = helper.wait("heard")
        check(words(news["text"]) == words(question), f"voice {voice}, {pitch} higher, {lengths[-1]:.1f} s: {news['text']!r}")
        helper.process.stdin.close()
    check(abs(lengths[1] / lengths[0] - 1) < 0.1, "a higher voice isn't a faster one")

    noise = open(f"{OUT}/stderr").read()
    check(not any(word in noise.lower() for word in ("cat", "sentence", "morning")),
          f"nothing of it in the {len(noise)} letters on stderr")
    print("all good" if not failed else f"{failed} BAD")
    sys.exit(failed > 0)



def other(code):
    """She says a sentence in this language, and has to hear nearly the same letters."""
    sentence = {"ne": "नमस्ते, आज मौसम कस्तो छ?", "hi": "क्या आप मुझे बता सकते हैं कि आज शहर में मौसम कैसा है?",
                "es": "¿Qué tiempo hace hoy en la montaña?", "de": "Wie wird das Wetter morgen in den Bergen?"}[code]
    # Letters and their marks: no spaces, no punctuation.
    letters = lambda text: [one for one in text.lower() if unicodedata.category(one)[0] in "LM"]
    for name in ("log", "stderr"):
        open(f"{OUT}/{name}", "w").close()
    helper = Helper("2", "2", code)
    print(f"say to first sound: {say(helper, sentence):.2f} s with loading the model")
    save(f"language-{code}")
    spoken = to_microphone()
    fresh()
    helper.do("listen")
    helper.wait("listening")
    helper.wait("thinking")
    heard, news = helper.wait("heard")
    end = notes("mic-said")[0][0]
    alike = difflib.SequenceMatcher(None, letters(sentence), letters(news["text"])).ratio()
    print(f"end of speech to heard: {heard - end:.2f} s with loading the model, for {spoken:.1f} s of speech")
    print(f"memory: with both models {helper.memory()}")
    check(alike > 0.75, f"{alike:.0%} alike: {sentence!r} was heard as {news['text']!r}")
    helper.process.stdin.close()
    print("all good" if not failed else f"{failed} BAD")
    sys.exit(failed > 0)


if "--language" in sys.argv:
    other(sys.argv[sys.argv.index("--language") + 1])
main()
