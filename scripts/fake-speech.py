#!/usr/bin/env python3
"""A stand-in for the two audio servers, so the voice path can be tested with no GPU.

It speaks the same two OpenAI endpoints `agentd` calls:

    POST /v1/audio/transcriptions   multipart, returns {"text": "..."}
    POST /v1/audio/speech          JSON, returns WAV bytes

The transcript is not really a transcript: the request is answered with whatever `--say`
holds, so the whole chain — recording, upload, transcript, tool call, spoken reply — can be
exercised end to end without a GPU, a model, or the network.

    python3 scripts/fake-speech.py --port 8898
    # in a settings file:
    #   [asr] base = "http://127.0.0.1:8898/v1"
    #         model = "fake"
    #   [tts] base = "http://127.0.0.1:8898/v1"
    #         model = "fake"
    ./target/debug/agentd --config /tmp/fake.toml --socket /tmp/duck.sock serve --web
"""

import argparse
import json
import math
import struct
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


def wav(seconds: float = 0.4, rate: int = 16000, freq: float = 440.0) -> bytes:
    """A short beep, in the one container every browser plays without argument."""
    frames = int(seconds * rate)
    samples = b"".join(
        struct.pack("<h", int(6000 * math.sin(2 * math.pi * freq * i / rate)))
        for i in range(frames)
    )
    header = b"RIFF" + struct.pack("<I", 36 + len(samples)) + b"WAVEfmt "
    header += struct.pack("<IHHIIHH", 16, 1, 1, rate, rate * 2, 2, 16)
    return header + b"data" + struct.pack("<I", len(samples)) + samples


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    said = "你好鸭子"
    spoken: list[str] = []

    def log_message(self, fmt, *args):  # quieter than the default
        sys.stderr.write("fake-speech: " + fmt % args + "\n")

    def _json(self, code: int, payload) -> None:
        body = json.dumps(payload, ensure_ascii=False).encode()
        self.send_response(code)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        # A health probe, and the list of what has been spoken — useful when a reply sounds
        # wrong on the page and the question is whether the model or the mouth is at fault.
        if self.path.rstrip("/") in ("/v1", "/healthz"):
            self._json(200, {"ok": True, "spoken": self.spoken[-10:]})
        elif self.path.rstrip("/") == "/spoken":
            self._json(200, {"spoken": self.spoken})
        else:
            self._json(404, {"error": f"no route {self.path}"})

    def do_POST(self):
        length = int(self.headers.get("content-length") or 0)
        body = self.rfile.read(length) if length else b""
        route = self.path.rstrip("/")

        if route.endswith("/audio/transcriptions"):
            if not body:
                return self._json(400, {"error": "empty upload"})
            # Whisper-shaped answer: `text` is all agentd reads.
            return self._json(200, {"text": self.said, "language": "zh"})

        if route.endswith("/audio/speech"):
            try:
                payload = json.loads(body or b"{}")
            except json.JSONDecodeError:
                return self._json(400, {"error": "body is not json"})
            text = (payload.get("input") or "").strip()
            if not text:
                return self._json(400, {"error": "nothing to say"})
            self.spoken.append(text)
            if len(self.spoken) > 50:
                del self.spoken[:-50]
            audio = wav()
            self.send_response(200)
            self.send_header("content-type", "audio/wav")
            self.send_header("content-length", str(len(audio)))
            self.end_headers()
            self.wfile.write(audio)
            return

        return self._json(404, {"error": f"no route {self.path}"})


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=8898)
    parser.add_argument("--say", default=Handler.said, help="what every recording is heard as")
    args = parser.parse_args()
    Handler.said = args.say

    server = ThreadingHTTPServer((args.host, args.port), Handler)
    print(f"fake speech: http://{args.host}:{args.port}/v1  (every recording sounds like {args.say!r})")
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
