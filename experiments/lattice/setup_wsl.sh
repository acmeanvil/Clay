#!/usr/bin/env bash
# Set up a Linux machine (or WSL2 on Windows) for Clay's lattice experiments, then check
# it reproduces a known result. Run from anywhere:
#
#     bash experiments/lattice/setup_wsl.sh
#
# It expects Puzzle checked out next to Clay (or at $PUZZLE), inside the Linux file
# system: running Windows programs on /mnt/c from Linux works but is slow and mixes path
# styles. It installs Rust and pixi if they're missing, builds Clay, installs Puzzle's
# CalculiX (with PARDISO) and Code_Aster environments, and solves one periodic cell.
#
# On WSL2, give Linux the machine's memory first: in %UserProfile%\.wslconfig on Windows
#
#     [wsl2]
#     memory=120GB
#     processors=32
#
# then `wsl --shutdown` from Windows and open WSL again (the default is half the memory).
set -euo pipefail

CLAY="$(cd "$(dirname "$0")/../.." && pwd)"
PUZZLE="${PUZZLE:-$CLAY/../Puzzle}"
say() { printf '\n== %s\n' "$*"; }

say "Machine"
echo "cores: $(nproc), memory: $(free -g | awk '/Mem:/ {print $2}') GB"
case "$CLAY" in /mnt/*) echo "warning: Clay is on the Windows file system ($CLAY); builds and meshes will be slow. Clone it under ~ instead." ;; esac

say "Build tools"
missing=()
for tool in git curl cc pkg-config python3; do command -v "$tool" >/dev/null || missing+=("$tool"); done
if ((${#missing[@]})); then
    echo "missing: ${missing[*]}"
    echo "install them with: sudo apt update && sudo apt install -y build-essential pkg-config curl git python3"
    exit 1
fi

say "Rust"
if ! command -v cargo >/dev/null; then
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
    # shellcheck disable=SC1091
    source "$HOME/.cargo/env"
fi
cargo --version

say "pixi"
if ! command -v pixi >/dev/null; then
    curl -fsSL https://pixi.sh/install.sh | bash
    export PATH="$HOME/.pixi/bin:$PATH"
fi
pixi --version

say "Puzzle at $PUZZLE"
if [ ! -f "$PUZZLE/pixi.toml" ]; then
    echo "no Puzzle checkout there: clone it (git clone <your Puzzle repository> $PUZZLE), or set PUZZLE"
    exit 1
fi
(cd "$PUZZLE" && git log --oneline -1 && git status --short | head -5)
cd "$PUZZLE"
# --frozen keeps Puzzle's lock file as it is.
pixi install --frozen -e dev
pixi install --frozen -e calculix-pardiso
pixi install --frozen -e code-aster || echo "warning: the code-aster environment didn't install"
if [ ! -x .pixi/envs/calculix-pardiso/bin/ccx ]; then
    say "Building CalculiX with PARDISO (several minutes)"
    pixi run --frozen -e dev puzzle solvers --build
fi
ls -la .pixi/envs/calculix-pardiso/bin/ccx

say "Clay"
cd "$CLAY"
cargo build --release -p clay-core --example export
cargo test --release -p clay-core tetmesh

say "Check: one periodic cell (1.5 mm gyroid, 0.5 mm mesh)"
export PUZZLE
export CLAY_THREADS="${CLAY_THREADS:-$(lscpu -p=core | grep -v '^#' | sort -u | wc -l)}"
echo "threads: $CLAY_THREADS"
cd "$CLAY/experiments/lattice"
python3 periodic.py --walls 1.5 --mesh 0.5 --work /tmp/clay-check | tee /tmp/clay-check.json
python3 - <<'EOF'
import json
r = json.loads(open("/tmp/clay-check.json").read().splitlines()[-1])
want = 0.2202  # on the Mac, 2026-11-26
off = r["E_over_Es"] / want - 1
print(f"E*/Es {r['E_over_Es']:.4f} (Mac: {want}), {off:+.2%}; solved in {r['solve_s']} s")
raise SystemExit(0 if abs(off) < 0.002 else "doesn't match the Mac's result")
EOF
say "Ready: run experiments/lattice/run_m2.sh"
