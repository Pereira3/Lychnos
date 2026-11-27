#!/usr/bin/env bash
# Model files management, run as root inside the distro from the project folder.
#   models.sh download <id> <hf-repo[:quant]> [keep-dir] -> copies <id>.gguf from keep-dir if present, else downloads it
#                                                             (resumable, with progress) into the models volume
#   models.sh list                              -> prints the ids of fully downloaded models
#   models.sh size                              -> total size of downloaded models (e.g. 18G), empty if none
#   models.sh export <dir>                      -> copies all downloaded models to <dir> (used by Uninstall)
#   models.sh clean-cache                       -> removes leftovers of the old automatic downloads
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"; cd "$ROOT"
dc() { bash "$ROOT/app/scripts/dc.sh" "$@"; }

VOL=/var/lib/docker/volumes/local-ai_models/_data
ensure_volume() { [ -d "$VOL" ] || dc up --no-start >/dev/null 2>&1; }

case "${1:-}" in
  download)
    ensure_volume
    id="$2"; spec="$3"; keep="${4:-}"
    repo="${spec%%:*}"; quant=""
    [ "$spec" != "$repo" ] && quant="${spec#*:}"
    dest="$VOL/$id.gguf"
    if [ -f "$dest" ]; then echo "  -> $id already downloaded"; exit 0; fi
    if [ -n "$keep" ] && [ -f "$keep/$id.gguf" ]; then
      echo "  -> Found a kept copy in $keep - copying it instead of downloading (a few minutes)"
      cp "$keep/$id.gguf" "$dest.part" && mv "$dest.part" "$dest"
      echo "  -> $id ready"
      exit 0
    fi

    file="$(curl -fsSL -m 30 "https://huggingface.co/api/models/$repo" | python3 -c '
import sys, json
q = sys.argv[1].lower()
fs = [s["rfilename"] for s in json.load(sys.stdin)["siblings"]
      if s["rfilename"].endswith(".gguf") and "mmproj" not in s["rfilename"].lower()]
m = [f for f in fs if q in f.lower()] if q else fs
print(sorted(m, key=len)[0] if m else "")' "$quant")" || true

    if [ -z "$file" ]; then
      echo "ERROR: could not find a GGUF file for $spec on Hugging Face (network blocked or wrong name)." >&2
      exit 1
    fi
    case "$file" in *-of-0*) echo "ERROR: $file is split into parts; pick another model." >&2; exit 1;; esac

    echo "  -> Downloading $repo/$file"
    echo "     (resumes where it stopped if interrupted; run Setup again to continue)"
    if ! curl -fL -C - --retry 10 --retry-delay 5 --retry-all-errors --progress-bar \
         -o "$dest.part" "https://huggingface.co/$repo/resolve/main/$file"; then
      echo "ERROR: download failed. If this keeps happening, the network may be blocking Hugging Face downloads." >&2
      exit 1
    fi
    mv "$dest.part" "$dest"
    echo "  -> $id downloaded"
    ;;

  list)
    ensure_volume
    for f in "$VOL"/*.gguf; do [ -e "$f" ] && basename "$f" .gguf; done; true
    ;;

  size)
    ls "$VOL"/*.gguf >/dev/null 2>&1 && du -ch "$VOL"/*.gguf | tail -n 1 | cut -f1
    true
    ;;

  export)
    dir="$2"; mkdir -p "$dir"
    for f in "$VOL"/*.gguf; do
      [ -e "$f" ] || continue
      b="$(basename "$f")"
      if [ -f "$dir/$b" ] && [ "$(stat -c %s "$f")" = "$(stat -c %s "$dir/$b")" ]; then
        echo "  -> $b already kept"
      else
        echo "  -> Copying $b ($(du -h "$f" | cut -f1))"
        cp "$f" "$dir/$b.part" && mv "$dir/$b.part" "$dir/$b"
      fi
    done
    ;;

  clean-cache)
    rm -rf "$VOL"/models--* "$VOL"/.locks
    ;;

  *)
    echo "usage: $0 download <id> <repo[:quant]> [keep-dir] | list | size | export <dir> | clean-cache" >&2; exit 2 ;;
esac
