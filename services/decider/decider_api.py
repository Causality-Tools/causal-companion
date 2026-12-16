"""Private authenticated HTTP adapter for the publisher's native Decider SDK."""
import hmac
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import logging
import math
import os
from pathlib import Path
import queue
import threading
import time
import warnings


MODEL_ID = "perplexity-ai/pplx-decider-v1.3"
REVISION = "9c2ebb27470d3dec2ad7ab727727e40d142c7213"
MAX_BODY = 2 * 1024 * 1024
MAX_QUESTIONS = 128
# How many requests may be in hand, and how many tokens one pass over the model takes: the weights are read
# once a pass, whatever it holds, so requests that wait together go together.
AT_ONCE = int(os.environ.get("DECIDER_AT_ONCE", "2"))
# Past some 4,000 tokens the 8-bit multiplication outgrows the GPU's cache and falls to a third of its speed.
PASS_TOKENS = int(os.environ.get("DECIDER_PASS_TOKENS", "3400"))
GATHER_SECONDS = 0.015
SLOTS = threading.BoundedSemaphore(AT_ONCE)
PACKER = None
MODEL = None
API_KEY = None
HEALTH = None
MODE = os.environ.get("DECIDER_MODE", "separate")
FAST = os.environ.get("DECIDER_FAST", "0") == "1"
FP8 = os.environ.get("DECIDER_FP8", "0") == "1"
FUSED = os.environ.get("DECIDER_FUSED", "1") == "1"


def validate_request(body):
    if not isinstance(body, dict):
        raise ValueError("Expected a JSON object")
    if set(body) - {"state", "questions", "images", "temperature"}:
        raise ValueError("Unexpected request field")
    if not isinstance(body.get("state"), (str, dict, list)):
        raise ValueError("state must be text, an object, or a list")
    questions = body.get("questions")
    if not isinstance(questions, dict) or not 1 <= len(questions) <= MAX_QUESTIONS:
        raise ValueError("questions must contain 1 to 128 named questions")
    for key, question in questions.items():
        if not isinstance(key, str) or not isinstance(question, dict):
            raise ValueError("Questions must be named JSON objects")
        if question.get("type") not in ("choice", "noul", "score", "locate"):
            raise ValueError("Unsupported question type")
    images = body.get("images", [])
    if not isinstance(images, list) or len(images) > 4:
        raise ValueError("images must be a list of at most four inline images")
    if any(not isinstance(image, str) or not image.startswith("data:image/") or ";base64," not in image
           for image in images):
        raise ValueError("Only inline base64 image data is accepted; file paths and URLs are not accepted")
    temperature = body.get("temperature")
    if temperature is not None and (isinstance(temperature, bool) or not isinstance(temperature, (float, int))
                                    or not math.isfinite(temperature) or temperature <= 0):
        raise ValueError("temperature must be a finite positive number")
    return {k: v for k, v in body.items() if k != "temperature"}, temperature


def fused_convolution():
    """The publisher's ``isolated_conv`` (a 4-tap depthwise convolution summed in 32 bits), its steps compiled into
    one kernel: run one by one they were 30% of a pass. The same sums in the same order."""
    import torch
    from pplx_decider import fast

    def summed(x, weight, prev):
        taps = weight.shape[-1]
        xf = x.float()
        out = xf * weight[:, taps - 1, None].float()
        for shift in range(1, taps):
            idx = prev[shift - 1]
            out = out + xf[..., idx.clamp(min=0)] * (idx >= 0).float() * weight[:, taps - 1 - shift, None].float()
        return out.to(x.dtype)

    compiled = torch.compile(summed, dynamic=True)

    @torch.compiler.disable
    def convolution(x, weight, seqpos):
        return compiled(x, weight, fast._PACK["iso"]["prev"])

    return convolution


def tokens(request):
    """About how many tokens a request reads: some four characters each, and what stands round each question."""
    def chars(value):
        return len(value) if isinstance(value, str) else len(json.dumps(value)) if value else 0
    total = 60 + chars(request["state"]) / 4
    for question in request["questions"].values():
        options = question.get("criteria") or ["No / false", "Yes / true"]
        pairs = options.items() if isinstance(options, dict) else (("", o) for o in options)
        total += 8 + chars(question.get("instructions")) / 4 + sum(3 + (chars(k) + chars(v)) / 4 for k, v in pairs)
    return total


class Waiting:
    def __init__(self, request, temperature, size):
        self.request, self.temperature, self.size = request, temperature, size
        self.locates = any(q.get("type") == "locate" for q in request["questions"].values())
        self.done, self.response, self.error = threading.Event(), None, None


PROFILE = Path("/tmp/profile")


def profiled(model, requests, temperature):
    """One pass; where /tmp/profile is there (docker exec ... touch), its time by operation goes beside it."""
    if not PROFILE.exists():
        return model.decide(requests, temperature=temperature)
    from torch.profiler import ProfilerActivity, profile
    PROFILE.unlink()
    with profile(activities=[ProfilerActivity.CPU, ProfilerActivity.CUDA], record_shapes=True) as run:
        answers = model.decide(requests, temperature=temperature)
    Path("/tmp/profile.txt").write_text(
        run.key_averages().table(sort_by="self_cuda_time_total", row_limit=45, max_name_column_width=70)
        + run.key_averages(group_by_input_shape=True).table(sort_by="self_cuda_time_total", row_limit=40, max_name_column_width=50, max_shapes_column_width=90))
    return answers


class Packer:
    """One thread owns the model: each pass takes the requests that came while the last one ran."""

    def __init__(self, model):
        self.model, self.waiting, self.held = model, queue.Queue(), None
        threading.Thread(target=self.run, daemon=True).start()

    def decide(self, request, temperature, size):
        item = Waiting(request, temperature, size)
        self.waiting.put(item)
        item.done.wait()
        if item.error is not None:
            raise item.error
        return item.response

    def gather(self):
        first, self.held = self.held or self.waiting.get(), None
        together, size, until = [first], first.size, time.monotonic() + GATHER_SECONDS
        while len(together) < AT_ONCE and not first.locates:
            try:
                item = self.waiting.get(timeout=max(0.0, until - time.monotonic()))
            except queue.Empty:
                break
            if item.locates or item.temperature != first.temperature or size + item.size > PASS_TOKENS:
                self.held = item
                break
            together.append(item)
            size += item.size
        return together

    def run(self):
        while True:
            together = self.gather()
            started = time.monotonic()
            try:
                answers = profiled(self.model, [i.request for i in together], together[0].temperature)
                for item, response in zip(together, answers, strict=True):
                    item.response = response
            except Exception as error:
                if len(together) == 1:
                    together[0].error = error
                else:
                    # One request at fault fails alone, never those it was packed with.
                    for item in together:
                        try:
                            item.response = self.model.decide(item.request, temperature=item.temperature)
                        except Exception as own:
                            item.error = own
            logging.info("pass requests=%d seconds=%.2f", len(together), time.monotonic() - started)
            for item in together:
                item.done.set()


class Handler(BaseHTTPRequestHandler):
    server_version = "CausalityDecider/1"

    def log_message(self, message, *args):
        # No headers, request bodies, model inputs, or credentials enter access logs.
        logging.info("http status=%s", args[1] if len(args) > 1 else "unknown")

    def respond(self, code, data):
        payload = json.dumps(data, allow_nan=False).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(payload)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(payload)

    def authenticated(self):
        supplied = self.headers.get("Authorization", "")
        return hmac.compare_digest(supplied.encode(), ("Bearer " + API_KEY).encode())

    def do_GET(self):
        if self.path == "/health":
            self.respond(200, HEALTH)
        elif self.path == "/v1/models":
            if not self.authenticated():
                self.respond(401, {"error": "Bearer authentication required"})
                return
            self.respond(200, {"object": "list", "data": [{"id": MODEL_ID, "object": "model",
                         "owned_by": "perplexity-ai", "capabilities": ["choice", "noul", "score", "locate"]}]})
        else:
            self.respond(404, {"error": "Unknown endpoint"})

    def do_POST(self):
        if self.path != "/v1/decisions":
            self.respond(404, {"error": "Unknown endpoint"})
            return
        if not self.authenticated():
            self.respond(401, {"error": "Bearer authentication required"})
            return
        try:
            length = int(self.headers.get("Content-Length", "0"))
            if not 0 < length <= MAX_BODY:
                self.respond(413, {"error": "Request body must be between 1 byte and 2 MiB"})
                return
            body = json.loads(self.rfile.read(length))
            request, temperature = validate_request(body)
        except (ValueError, TypeError, UnicodeDecodeError):
            self.respond(400, {"error": "Invalid decision request"})
            return
        if not SLOTS.acquire(blocking=False):
            self.respond(429, {"error": "Inference queue is full; retry later"})
            return
        try:
            response = PACKER.decide(request, temperature, tokens(request))
            # Preserve the publisher's response and probability semantics.
            self.respond(200, response)
        except ValueError as error:
            logging.warning("request rejected type=%s", type(error).__name__)
            self.respond(400, {"error": "Request violates the model schema or context limit"})
        except Exception as error:
            logging.error("inference failed type=%s", type(error).__name__)
            self.respond(503, {"error": "Inference failed; inspect service diagnostics"})
        finally:
            SLOTS.release()


def main():
    global API_KEY, MODEL, HEALTH, PACKER
    import torch
    from PIL import Image
    from pplx_decider import Decider

    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(levelname)s %(message)s")
    API_KEY = Path("/run/secrets/api-key").read_text().strip()
    if len(API_KEY) < 32:
        raise RuntimeError("API key is missing or too short")
    Image.MAX_IMAGE_PIXELS = 16_000_000
    warnings.simplefilter("error", Image.DecompressionBombWarning)
    if not torch.cuda.is_available():
        raise RuntimeError("CUDA GPU is unavailable")
    checkpoint = Path("/models/decider")
    verified = json.loads((checkpoint / ".snapshot-verified.json").read_text())
    if verified["repo"] != MODEL_ID or verified["revision"] != REVISION:
        raise RuntimeError("Checkpoint is not the verified pinned publisher release")
    logging.info("loading model=%s revision=%s precision=BF16 mode=%s fast=%s fp8=%s", MODEL_ID, REVISION, MODE, FAST, FP8)
    MODEL = Decider.from_pretrained(checkpoint, device="cuda", fast=False, mode=MODE,
                                   locate=True, max_length=32768, batch_tokens=8192, cpu_threads=8)
    parameter = next(MODEL.backbone.parameters())
    if parameter.dtype != torch.bfloat16 or parameter.device.type != "cuda":
        raise RuntimeError("Model did not load as CUDA BF16")
    # Exercise lazy Locate loading before advertising readiness.
    MODEL.decide({"state": "Reference code INV-2048.", "questions": {
        "reference": {"type": "locate", "instructions": "Reference code"}}})
    if FAST:
        # One copy of the weights, two programs over it: decisions take the publisher's packed path and
        # Locate, whose adapter is off outside its own questions, keeps the reference path.
        from pplx_decider.fast import FastPath
        from pplx_decider.model import FastOptions
        MODEL.fast = FastPath(MODEL, FastOptions(fp8=FP8))
        if FUSED and MODE == "isolated":
            MODEL.fast.conv = fused_convolution()
        MODEL.warmup()
    HEALTH = {"status": "ready", "model": MODEL_ID, "revision": REVISION, "dtype": "bfloat16, multiplied in fp8" if FP8 else "bfloat16",
              "device": torch.cuda.get_device_name(), "torch": torch.__version__, "cuda": torch.version.cuda,
              "mode": MODE, "fast": FAST, "fp8": FP8, "fused": FUSED, "locate": MODEL.locate is not None, "max_length": 32768,
              "at_once": AT_ONCE}
    logging.info("service ready; native decision and Locate paths loaded")
    PACKER = Packer(MODEL)
    ThreadingHTTPServer.request_queue_size = 64
    server = ThreadingHTTPServer(("0.0.0.0", 8000), Handler)
    server.daemon_threads = True
    server.serve_forever()


if __name__ == "__main__":
    main()
