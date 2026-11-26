#!/usr/bin/env bash
# Milestone 2's homogenisation study, in stages, one solve at a time. Results are appended
# to results/m2b/*.jsonl (one JSON object per line); a stage that fails says so and the
# rest go on.
#
#     bash experiments/lattice/run_m2.sh cells slabs beams      # the 0.5 mm study
#     bash experiments/lattice/run_m2.sh converge               # finer meshes (64 GB+)
#
# Stages:
#   cells     bulk constants: periodic unit cells, three walls (and 0.4, 0.25 mm for 1.5)
#   slabs     the free-face inset δ: slabs 1–3 cells thick, and four phases
#   beams     real-lattice cantilevers (route A) for the comparison
#   converge  the same at finer meshes: cells and slabs at 0.4 and 0.25 mm, beams at 0.4
#             (a 0.4 mm beam needs about 30 GB)
#   fine      the 3-cell 1.5 mm beam at 0.25 mm, on its own (roughly 80-100 GB)
set -uo pipefail
cd "$(dirname "$0")"
out="${OUT:-results/m2b}"  # another machine: OUT=results/m2b-<name>, merged later
mkdir -p "$out"
work="${WORK:-/tmp/clay-m2}"
fail() { echo "FAILED: $*" >&2; }
cells() { python3 periodic.py --out "$out/periodic.jsonl" --work "$work/cells" "$@" || fail periodic "$@"; }
slabs() { python3 slab.py --bulk "${BULK:-$out/periodic.jsonl}" --out "$out/slab.jsonl" --work "$work/slabs" "$@" || fail slab "$@"; }
beam() { python3 study.py --beam --out "$out/beams.jsonl" --work "$work/beams" "$@" || fail beam "$@"; }

for stage in "$@"; do
    echo "== $stage ($(date +%H:%M))"
    case "$stage" in
    cells)
        cells --walls 1.0 1.5 2.0 --mesh 0.5
        cells --walls 1.5 --mesh 0.4 0.25
        ;;
    slabs)
        slabs --walls 1.0 1.5 2.0 --cells 1 2 3 --mesh 0.5
        slabs --walls 1.5 --cells 2 --phases 2.5 5.0 7.5 --mesh 0.5
        ;;
    beams)
        beam --walls 1.0 1.5 2.0 --mesh 0.5
        beam --walls 1.5 --mesh 0.5 --shift 2.5
        beam --walls 1.5 --mesh 0.5 --along 4 --across 3
        beam --walls 1.5 --mesh 0.5 --along 3
        beam --walls 1.5 --mesh 0.4 --along 3
        ;;
    converge)
        cells --walls 1.0 2.0 --mesh 0.4 0.25
        slabs --walls 1.0 1.5 2.0 --cells 2 --mesh 0.4
        slabs --walls 1.0 1.5 2.0 --cells 2 --mesh 0.25
        beam --walls 1.0 1.5 2.0 --mesh 0.4
        ;;
    fine)
        # The 3-cell beam at 0.25 mm (the Mac ran it at 0.5 and 0.4), alone: roughly
        # 80-100 GB, so raise WSL's memory in .wslconfig and run nothing else beside it.
        # (The 6-cell beam at 0.25 mm would need 150 GB or more.)
        beam --walls 1.5 --mesh 0.25 --along 3
        ;;
    *) fail "unknown stage $stage" ;;
    esac
done
echo "== done ($(date +%H:%M))"
