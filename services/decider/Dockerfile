# The decision service. `build.sh` puts the publisher's library and licence beside this file first.
FROM python@sha256:209c477b2d5268b578d813ae5a4668682b55252a5b32ad1148dd49e937119101

ENV PYTHONUNBUFFERED=1 PIP_DISABLE_PIP_VERSION_CHECK=1 \
    NVIDIA_VISIBLE_DEVICES=all NVIDIA_DRIVER_CAPABILITIES=compute,utility \
    HF_HUB_OFFLINE=1 TRANSFORMERS_OFFLINE=1 HF_HUB_DISABLE_TELEMETRY=1 \
    HF_HOME=/cache/huggingface TORCH_HOME=/cache/torch TRITON_CACHE_DIR=/cache/triton

# gcc: the GPU kernels are compiled as the service starts.
RUN apt-get update && apt-get install -y --no-install-recommends libgomp1 gcc libc6-dev \
    && rm -rf /var/lib/apt/lists/*
RUN python -m pip install --no-cache-dir torch==2.14.0 torchvision==0.29.0 \
    --index-url https://download.pytorch.org/whl/cu130
COPY publisher/requirements.txt /opt/decider-requirements.txt
RUN python -m pip install --no-cache-dir -r /opt/decider-requirements.txt
COPY publisher/source /opt/decider-sdk
COPY publisher/LICENSE publisher/NOTICE /opt/decider-sdk/
RUN python -m pip install --no-cache-dir --no-deps /opt/decider-sdk
COPY check_runtime.py /opt/service/check_runtime.py
RUN python /opt/service/check_runtime.py
COPY requirements-fast.lock /opt/requirements-fast.lock
RUN python -m pip install --no-cache-dir --no-deps --only-binary :all: --require-hashes -r /opt/requirements-fast.lock \
    && python -m pip install --no-cache-dir --no-deps --only-binary :all: einops==0.8.2
COPY decider_api.py /opt/service/decider_api.py

# As we run it: each request read once, the packed path, 8-bit, eight requests at once.
ENV DECIDER_MODE=isolated DECIDER_FAST=1 DECIDER_FP8=1 DECIDER_AT_ONCE=8 DECIDER_PASS_TOKENS=3400
RUN groupadd --gid 1000 inference && useradd --uid 1000 --gid inference --create-home inference
USER inference
WORKDIR /opt/service
EXPOSE 8000
HEALTHCHECK --interval=30s --timeout=5s --start-period=10m --retries=3 \
    CMD python -c "import urllib.request; urllib.request.urlopen('http://127.0.0.1:8000/health', timeout=3)"
CMD ["python", "/opt/service/decider_api.py"]
