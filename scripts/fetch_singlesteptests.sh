#!/usr/bin/env bash
# Fetches a SingleStepTests suite (never committed) into a folder of your own.
#   scripts/fetch_singlesteptests.sh 65816 /path/to/sst65816     (then RC_SST_65816=/path/to/sst65816 cargo test --release ...)
#   scripts/fetch_singlesteptests.sh spc700 /path/to/sstspc700
#   scripts/fetch_singlesteptests.sh sm83 /path/to/sstsm83     (167 MB)
#   scripts/fetch_singlesteptests.sh v30 /path/to/sstv30       (its folders core and interrupts)
# 65816 is about 3.3 GB: 512 files (an opcode in each of emulation and native mode).
set -euo pipefail
suite=${1:?suite: 65816, spc700, sm83 or v30}
dir=${2:?folder}
mkdir -p "$dir"
cd "$dir"
if [ "$suite" = v30 ]; then
  # pinned: the files are the MOO format, version 1.2
  commit=2ba1d259fa3fc9a334f2825595454d7fc70e539a
  for part in core:core tin_instruction:interrupts; do
    from=v1/full/${part%%:*} to=${part##*:}
    mkdir -p "$to"
    curl -sf --retry 3 "https://api.github.com/repos/SingleStepTests/v30/contents/$from?ref=$commit" |
      grep -o '"name": "[^"]*\.MOO\.gz"' | cut -d'"' -f4 |
      xargs -P 8 -I{} sh -c '[ -s "'"$to"'/{}" ] || curl -sf --retry 3 -o "'"$to"'/{}" "https://raw.githubusercontent.com/SingleStepTests/v30/'"$commit/$from"'/{}"'
    echo "done: $(ls "$to" | wc -l) files in $dir/$to"
  done
  exit
fi
case "$suite" in
  65816) names=$(for i in $(seq 0 255); do h=$(printf '%02x' "$i"); echo "$h.e.json"; echo "$h.n.json"; done); path=v1 ;;
  spc700) names=$(for i in $(seq 0 255); do printf '%02x.json\n' "$i"; done); path=v1 ;;
  sm83) # the eleven codes that are no instruction have no file; `cb 00.json` has a space in its name
    bad=" cb d3 db dd e3 e4 eb ec ed f4 fc fd "
    names=$(for i in $(seq 0 255); do h=$(printf '%02x' "$i"); case "$bad" in *" $h "*) ;; *) echo "$h.json" ;; esac; echo "cb%20$h.json"; done); path=v1 ;;
  *) echo "unknown suite $suite" >&2; exit 1 ;;
esac
echo "$names" | xargs -P 8 -I{} sh -c '[ -s {} ] || curl -sf --retry 3 -o {} "https://raw.githubusercontent.com/SingleStepTests/'"$suite"'/main/'"$path"'/{}"'
echo "done: $(ls | wc -l) files in $dir"
