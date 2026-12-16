# The decision service

Serves **Decider v1.3** ([perplexity-ai/pplx-decider-v1.3](https://huggingface.co/perplexity-ai/pplx-decider-v1.3), 27B,
Apache-2.0), the decision model Causal Companion works with, on a machine of yours. It puts the publisher's own library
behind a small HTTP service with a key, and reads up to eight requests in one pass over the model, which is where a
map's speed comes from.

**What it has run on**: one NVIDIA DGX Spark (Arm, 128 GB of memory), in 8-bit, where one reading showed 34 GiB of GPU
memory in use. Nothing else has been tried.

Built and started there once from this folder, on 16 December 2026: the image took 4 minutes, and the service was ready
8 minutes after it was started. The app then mapped the public sample with it in 4 minutes 53 seconds. The download
script checked a whole model folder and fetched two of its small files; it has not yet fetched the whole 55 GB.

## Set it up

You need Docker with NVIDIA's container toolkit, Python 3, and about 70 GB of disk (the model and the image).

```sh
# 1. The model, about 55 GB, each file checked against its published hash
python3 download_model.py perplexity-ai/pplx-decider-v1.3 9c2ebb27470d3dec2ad7ab727727e40d142c7213 "$HOME/models/decider"
# 2. The image
sh build.sh "$HOME/models/decider"
# 3. A key of your own, and the service on this machine's private address
openssl rand -hex 32 > "$HOME/decider-key" && chmod 600 "$HOME/decider-key"
sh start.sh "$HOME/models/decider" "$HOME/decider-key" 192.168.1.20
```

The service takes about 8 minutes to be ready, and its first answers are slower than those after. The image holds the
library and no weights. The service reads nothing but the model's folder, and reaches no network
of its own accord. It is plain HTTP: keep it on a private network, or put HTTPS in front of it.

Then add it in the app, in Settings under Models, with its address and the key. Or from a terminal:

```sh
harness host add http://192.168.1.20:8000 --trust-private --api-key-stdin < decider-key
```

## What it answers

| Call | Key | Answer |
| --- | --- | --- |
| `GET /health` | No | That it is ready, and how it runs: the model, its precision, and `at_once`, the requests it takes together |
| `GET /v1/models` | Yes | The model and the questions it takes |
| `POST /v1/decisions` | Yes | One answer a question: `choice`, `noul` (yes or no), `score` or `locate` (words in the text) |

A request holds a `state`, the text to read, and 1 to 128 named `questions`, in the publisher's own form: its model card
describes each. A body is at most 2 MiB. When eight requests are in hand the next is told 429: ask again shortly.

## Its settings

Set in the `Dockerfile`, or with `--env` in `start.sh`:

| Setting | Here | What it does |
| --- | --- | --- |
| `DECIDER_MODE` | `isolated` | Reads a request's text once for all its questions; `separate` reads it again for each, and is slower |
| `DECIDER_FAST` | `1` | The publisher's packed path, with GPU kernels compiled as the service starts |
| `DECIDER_FP8` | `1` | Multiplies in 8-bit; `0` is 16-bit |
| `DECIDER_AT_ONCE` | `8` | The requests it takes together |
| `DECIDER_PASS_TOKENS` | `3400` | The most tokens in one pass; past some 4,000 a DGX Spark slows sharply |

8-bit and several requests in a pass each move an answer's probabilities slightly. On sixteen invented documents the
app found 148 of 194 causes in 8-bit and 150 in 16-bit.

## Whose code

The server and its scripts are Causal Companion's, Apache-2.0. `fused_convolution` in `decider_api.py` is the
library's `isolated_conv` with its steps compiled into one, named in the repository's `NOTICE`. The library comes with the
model's download and is not kept here.
