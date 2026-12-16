import importlib.metadata
import json
import platform
from pathlib import Path
import struct
import subprocess

dist = importlib.metadata.distribution("nvidia-cusparselt-cu13")
libraries = []
for file in dist.files or []:
    if ".so" in str(file):
        p = Path(dist.locate_file(file))
        if p.is_file():
            with p.open("rb") as f:
                header = f.read(64)
            libraries.append({"name": str(file), "elf_machine": struct.unpack("<H", header[18:20])[0]})
print(json.dumps({"platform": platform.platform(), "libc": platform.libc_ver(),
                  "cusparselt_wheel": dist.read_text("WHEEL"), "libraries": libraries}), flush=True)
import torch
print(json.dumps({"torch": torch.__version__, "cuda": torch.version.cuda}), flush=True)
result = subprocess.run(["python", "-m", "pip", "check"], capture_output=True, text=True)
if result.returncode:
    # NVIDIA labels this ARM server wheel 'sbsa' in WHEEL metadata, a tag pip
    # does not recognise. Accept only this exact metadata complaint after
    # verifying the actual binaries are AArch64; never suppress dependency errors.
    lines = [line.strip() for line in result.stdout.splitlines() if line.strip()]
    allowed = ["nvidia-cusparselt-cu13 0.8.1 is not supported on this platform"]
    if (lines != allowed or "Tag: py3-none-manylinux2014_sbsa" not in dist.read_text("WHEEL")
            or not libraries or any(item["elf_machine"] != 183 for item in libraries)):
        raise RuntimeError("Runtime dependency validation failed: " + result.stdout + result.stderr)
    print(json.dumps({"packaging_exception": "NVIDIA SBSA wheel metadata tag", "aarch64_binaries_verified": True}), flush=True)
else:
    print(result.stdout, end="", flush=True)
