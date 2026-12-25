#!/usr/bin/env bash
#
# Fetch the language model that scripts/bridge.py runs on this computer: 1.3 GB,
# Apache 2.0 licence, one exact version, checked before it is used.
#
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

FILE=Qwen3.5-2B-Q4_K_M.gguf
FROM=https://huggingface.co/unsloth/Qwen3.5-2B-GGUF/resolve/f6d5376be1edb4d416d56da11e5397a961aca8ae
SUM=aaf42c8b7c3cab2bf3d69c355048d4a0ee9973d48f16c731c0520ee914699223

[ -f "models/$FILE" ] && { echo "models/$FILE is already here"; exit 0; }
mkdir -p models
curl -fL --retry 3 -C - -sS -o "models/$FILE.part" "$FROM/$FILE"
if [ "$(shasum -a 256 "models/$FILE.part" | cut -d' ' -f1)" != "$SUM" ]; then
    rm -f "models/$FILE.part"
    echo "error: the download is not what it should be, and was deleted" >&2
    exit 1
fi
mv "models/$FILE.part" "models/$FILE"
echo "models/$FILE is ready"
