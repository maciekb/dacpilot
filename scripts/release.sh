#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: ./scripts/release.sh <patch|minor|major|X.Y.Z> [--commit]

Bumps the single-source workspace version in Cargo.toml (at release time — regular
PRs leave version untouched), refreshes Cargo.lock for workspace crates, and syncs
packaging templates (Homebrew/Winget).

SemVer guide:
  patch   Bugfixes and small improvements (0.1.0 -> 0.1.1)
  minor   New features or larger changes  (0.1.4 -> 0.2.0)
  major   1.0.0 or breaking changes       (0.2.0 -> 1.0.0)
  X.Y.Z   Explicit SemVer (e.g. 0.2.0 or 0.2.0-rc.1)

Examples:
  ./scripts/release.sh patch           # Update files and print next git steps
  ./scripts/release.sh minor --commit  # Also commit and create annotated tag
EOF
}

if [[ $# -lt 1 || $# -gt 2 ]]; then
  usage
  exit 2
fi

ARG="$1"
DO_COMMIT=0

if [[ $# -eq 2 ]]; then
  if [[ "$2" == "--commit" ]]; then
    DO_COMMIT=1
  else
    usage
    exit 2
  fi
fi

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

VERSION="$(python3 - "$ARG" <<'PY'
import re
import sys
import tomllib

arg = sys.argv[1]
with open("Cargo.toml", "rb") as f:
    current = tomllib.load(f)["workspace"]["package"]["version"]

if arg in ("patch", "minor", "major"):
    m = re.fullmatch(r"(\d+)\.(\d+)\.(\d+)", current)
    if not m:
        sys.exit(
            f"Error: current version '{current}' has a prerelease/build suffix; "
            "pass an explicit SemVer instead."
        )
    major, minor, patch = map(int, m.groups())
    if arg == "patch":
        print(f"{major}.{minor}.{patch + 1}")
    elif arg == "minor":
        print(f"{major}.{minor + 1}.0")
    else:
        print(f"{major + 1}.0.0")
else:
    if not re.fullmatch(r"\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?", arg):
        sys.exit(
            f"Error: invalid bump/version '{arg}' "
            "(expected patch, minor, major, or SemVer like 0.2.0)"
        )
    print(arg)
PY
)"

if [[ "$DO_COMMIT" -eq 1 ]]; then
  if [[ -n "$(git status --porcelain)" ]]; then
    echo "Error: working tree is not clean; commit or stash changes before using --commit." >&2
    exit 1
  fi
  if git rev-parse "v${VERSION}" >/dev/null 2>&1; then
    echo "Error: tag v${VERSION} already exists." >&2
    exit 1
  fi
fi

if ! command -v cargo >/dev/null 2>&1 && [[ -x "/opt/homebrew/opt/rustup/bin/cargo" ]]; then
  export PATH="/opt/homebrew/opt/rustup/bin:$PATH"
fi

python3 - "$VERSION" <<'PY'
import pathlib
import re
import sys

new_version = sys.argv[1]

# 1. Root Cargo.toml ([workspace.package] version — single source of truth for Rust + Tauri)
cargo_path = pathlib.Path("Cargo.toml")
cargo_text = cargo_path.read_text(encoding="utf-8")
updated_cargo, count = re.subn(
    r'(?ms)(^\[workspace\.package\][^\[]*?^version\s*=\s*")[^"]+(")',
    rf'\g<1>{new_version}\2',
    cargo_text,
    count=1,
)
if count != 1:
    sys.exit("Error: failed to locate [workspace.package] version in Cargo.toml")
cargo_path.write_text(updated_cargo, encoding="utf-8")

# 2. Homebrew Cask template
cask_path = pathlib.Path("packaging/homebrew/dacpilot.rb")
if cask_path.exists():
    cask_text = cask_path.read_text(encoding="utf-8")
    updated_cask = re.sub(
        r'(^\s*version\s+")[^"]+(")',
        rf'\g<1>{new_version}\2',
        cask_text,
        count=1,
        flags=re.MULTILINE,
    )
    cask_path.write_text(updated_cask, encoding="utf-8")

# 3. Winget manifest template
winget_path = pathlib.Path("packaging/winget/dacpilot.yaml")
if winget_path.exists():
    winget_text = winget_path.read_text(encoding="utf-8")
    updated_winget = re.sub(
        r'(^PackageVersion:\s*)\S+',
        rf'\g<1>{new_version}',
        winget_text,
        count=1,
        flags=re.MULTILINE,
    )
    updated_winget = re.sub(
        r'(/releases/download/v)[^/]+(/DacPilot_)[^_]+(_x64_en-US\.msi)',
        rf'\g<1>{new_version}\g<2>{new_version}\g<3>',
        updated_winget,
        count=1,
    )
    updated_winget = re.sub(
        r'(^\s*InstallerSha256:\s*)\S+',
        r'\1REPLACE_WITH_RELEASE_SHA256',
        updated_winget,
        count=1,
        flags=re.MULTILINE,
    )
    winget_path.write_text(updated_winget, encoding="utf-8")
PY

cargo update --workspace --offline

echo "Updated DacPilot version to ${VERSION}:"
git diff --stat -- Cargo.toml Cargo.lock packaging/

if [[ "$DO_COMMIT" -eq 1 ]]; then
  git add Cargo.toml Cargo.lock packaging/homebrew/dacpilot.rb packaging/winget/dacpilot.yaml
  git commit -m "Release v${VERSION}"
  git tag -a "v${VERSION}" -m "DacPilot v${VERSION}"
  echo ""
  echo "Created commit and tag v${VERSION}. Push to trigger the release workflow:"
  echo "  git push origin main --follow-tags"
else
  echo ""
  echo "Next steps:"
  echo "  git diff"
  echo "  git add Cargo.toml Cargo.lock packaging/ && git commit -m \"Release v${VERSION}\""
  echo "  git tag -a v${VERSION} -m \"DacPilot v${VERSION}\""
  echo "  git push origin main --follow-tags"
fi
