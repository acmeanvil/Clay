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
#             (see the memory warnings there)
#   aster     Code_Aster checked against CalculiX: a bar, then the 3-cell beam with each of
#             its linear solvers (time and peak memory: which can take the fine beam)
#   fine      the 3-cell 1.5 mm beam at 0.25 mm, on its own (roughly 80-100 GB)
#
# CalculiX solves with PARDISO, a direct solver; CCX_SOLVER overrides it. Don't use
# ITERATIVE CHOLESKY for results: on the 6 x 2 x 2 beams at 0.5 mm it read 4.7-9.6% too
# stiff, where PARDISO and Code_Aster agree (docs/milestone-2.md). PARDISO's factor ran out
# of 64 GB on the 4 x 3 beam (1.15M tetrahedra, 62 GB resident), so that beam is solved
# with Code_Aster's gcpc-sp instead (23.5 GB on the 6 x 2 x 2 1.5 mm beam, same answer).
set -uo pipefail
cd "$(dirname "$0")"
export CCX_SOLVER="${CCX_SOLVER:-PARDISO}"
out="${OUT:-results/m2b}"  # another machine: OUT=results/m2b-<name>, merged later
mkdir -p "$out"
work="${WORK:-/tmp/clay-m2}"
fail() { echo "FAILED: $*" >&2; }
cells() { python3 periodic.py --out "$out/periodic.jsonl" --work "$work/cells" "$@" || fail periodic "$@"; }
slabs() { python3 slab.py --bulk "${BULK:-$out/periodic.jsonl}" --out "$out/slab.jsonl" --work "$work/slabs" "$@" || fail slab "$@"; }
beam() { python3 study.py --beam --out "$out/beams.jsonl" --work "$work/beams" "$@" || fail beam "$@"; }
# Code_Aster against CalculiX on a solid bar, the same mesh (results to aster_bar.jsonl).
bar() {
    mkdir -p "$work/aster"
    echo 'cuboid([0, 0, 0], [40, 10, 10])' > "$work/aster/bar.rhai"
    (cd ../.. && cargo run --release -q -p clay-core --example export -- \
        "$work/aster/bar.rhai" "$work/aster/bar.inp" 1.0 0,0,0,40,10,10 2>/dev/null) &&
    python3 aster.py "$work/aster/bar.inp" --compare "$@" --work "$work/aster/bar-$*" \
        >> "$out/aster_bar.jsonl" && tail -c 200 "$out/aster_bar.jsonl" | grep -o '"aster_over_ccx.*' ||
    fail aster bar "$@"
}

echo "CalculiX solver: $CCX_SOLVER"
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
        beam --walls 1.5 --mesh 0.5 --along 4 --across 3 --solver aster:gcpc-sp
        beam --walls 1.5 --mesh 0.5 --along 3
        # Warning: not yet run with PARDISO at 0.4 mm. If it runs out of memory, add
        # --solver aster:gcpc-sp as above.
        beam --walls 1.5 --mesh 0.4 --along 3
        ;;
    converge)
        cells --walls 1.0 2.0 --mesh 0.4 0.25
        slabs --walls 1.0 1.5 2.0 --cells 2 --mesh 0.4
        slabs --walls 1.0 1.5 2.0 --cells 2 --mesh 0.25
        # Warning: these beams at 0.4 mm have about twice the tetrahedra of the 0.5 mm ones,
        # more than PARDISO managed in 64 GB, and gcpc-sp may not fit either (35.6 GB for the
        # 2.0 mm beam at 0.5 mm). Run them with more memory, or with --solver aster:gcpc-sp.
        beam --walls 1.0 1.5 2.0 --mesh 0.4
        ;;
    aster)
        # Code_Aster: a solid bar against CalculiX (they should agree to about 6 digits;
        # 2618.889 N/mm on the Mac), then the 3-cell beam with CalculiX and each of
        # Code_Aster's linear solvers, for k, time and peak memory. petsc needs a parallel
        # build: conda-forge's Code_Aster 18.1 is sequential, so it fails ("PETSc n'est pas
        # installé"). The rest agree with CalculiX to about 1e-7 (checked on a bar in WSL).
        # The CalculiX reference here is always PARDISO, whatever CCX_SOLVER says.
        CCX_SOLVER=PARDISO bar --method mumps
        CCX_SOLVER=PARDISO bar --method gcpc-sp
        CCX_SOLVER=PARDISO beam --walls 1.5 --mesh 0.5 --along 3
        beam --walls 1.5 --mesh 0.5 --along 3 --solver aster:mumps
        beam --walls 1.5 --mesh 0.5 --along 3 --solver aster:mumps-ooc
        beam --walls 1.5 --mesh 0.5 --along 3 --solver aster:gcpc-sp
        beam --walls 1.5 --mesh 0.5 --along 3 --solver aster:gcpc-inc
        beam --walls 1.5 --mesh 0.5 --along 3 --solver aster:petsc
        ;;
    fine)
        # The 3-cell beam at 0.25 mm (the Mac ran it at 0.5 and 0.4), alone: roughly
        # 80-100 GB, so raise WSL's memory in .wslconfig and run nothing else beside it.
        # (The 6-cell beam at 0.25 mm would need 150 GB or more.) FINE_SOLVER=aster:gcpc-sp
        # (say) solves it with Code_Aster instead, once the aster stage shows which fits.
        beam --walls 1.5 --mesh 0.25 --along 3 --solver "${FINE_SOLVER:-ccx}"
        ;;
    *) fail "unknown stage $stage" ;;
    esac
done
echo "== done ($(date +%H:%M))"
