set ignore-comments := true

# list the recipes
default:
  @just --list --unsorted

# fmt, supply chain, lint, docs (cheapest first)
check:
  cargo fmt --all --check
  cargo deny check
  cargo clippy --workspace --all-targets --all-features -- -D warnings
  RUSTDOCFLAGS="-D warnings" cargo doc --workspace --all-features --no-deps

# unit and integration tests through nextest, then doctests (nextest does not run those)
test *args:
  cargo nextest run --workspace --all-features {{ args }}
  cargo test --workspace --all-features --doc

# `check`, then `test`
check-test:
  just check
  just test

# `check-test`, scoped by cargo-delta to packages changed since `base` (incl. uncommitted)
check-delta base="main":
  #!/usr/bin/env bash
  set -euo pipefail
  impact() { cargo delta -c delta.toml impact --base-ref '{{ base }}' -f cargo-args "$@"; }
  # Modified packages need fmt; their dependents (affected) can break, so lint,
  # document and test those too.
  modified=$(impact --modified)
  affected=$(impact --affected 2>/dev/null)
  # cargo-deny checks the whole graph, not a package, so key it off its inputs.
  merge_base=$(git merge-base '{{ base }}' HEAD)
  if { git diff --name-only "$merge_base"; git ls-files --others --exclude-standard; } \
      | grep -qE '(^|/)(Cargo\.(toml|lock)|deny\.toml|justfile)$'; then
    supply_chain=changed
  fi
  if [ -z "$affected" ] && [ -z "${supply_chain:-}" ]; then
    echo "nothing to check since {{ base }}"
    exit 0
  fi
  echo "modified: ${modified:-none}"
  echo "affected: ${affected:-none}"
  [ -n "$modified" ] && cargo fmt --check $modified
  [ -n "${supply_chain:-}" ] && cargo deny check
  [ -z "$affected" ] && exit 0
  cargo clippy --all-targets --all-features $affected -- -D warnings
  RUSTDOCFLAGS="-D warnings" cargo doc --all-features --no-deps $affected
  cargo nextest run --all-features $affected

# apply rustc and clippy suggestions, then reformat
fix:
  # rustc's own suggestions (unused imports, edition idioms, etc.)
  cargo fix --workspace --all-targets --all-features --allow-dirty --allow-staged
  # clippy's suggestions, the aggressive pass
  cargo clippy --fix --workspace --all-targets --all-features --allow-dirty --allow-staged
  cargo fmt --all

init:
  rustup target add x86_64-apple-darwin
  rustup target add aarch64-apple-darwin

# fetch the newest macOS SDK from the latest osxcross-open-sdk release into `dest`
download-sdk dest=(home_directory() / ".local/share") flavour="open-sdk":
  #!/usr/bin/env python3
  # https://github.com/tpoechtrager/osxcross-open-sdk/releases
  import json, os, re, shutil, sys, tarfile, tempfile, urllib.request

  api = "https://api.github.com/repos/tpoechtrager/osxcross-open-sdk/releases/latest"
  headers = {"Accept": "application/vnd.github+json", "User-Agent": "download-sdk"}
  if token := os.environ.get("GITHUB_TOKEN"):
      headers["Authorization"] = f"Bearer {token}"
  with urllib.request.urlopen(urllib.request.Request(api, headers=headers)) as resp:
      release = json.load(resp)

  # Assets look like MacOSX26.5-open-sdk-<tag>.tar.xz; "open-core-sdk" is the
  # smaller variant. Pick the highest SDK version of the requested flavour.
  pattern = re.compile(r"MacOSX(\d+(?:\.\d+)*)-{{ flavour }}-.*\.tar\.xz")
  candidates = []
  for asset in release["assets"]:
      if m := pattern.fullmatch(asset["name"]):
          candidates.append((tuple(map(int, m[1].split("."))), m[1], asset))
  if not candidates:
      sys.exit(f"no {{ flavour }} assets in release {release['tag_name']}")
  _, version, asset = max(candidates, key=lambda c: c[0])

  # Install under a version-free name so `build` keeps working when a newer
  # SDK ships. The marker records which asset is installed, so a new release
  # (or a different flavour) replaces it and an unchanged one is skipped.
  dest = os.path.expanduser("{{ dest }}")
  sdk_dir = os.path.join(dest, "MacOSX.sdk")
  marker = os.path.join(sdk_dir, ".osxcross-open-sdk-asset")
  try:
      with open(marker) as f:
          installed = f.read().strip()
  except FileNotFoundError:
      installed = None
  if installed == asset["name"]:
      print(f"{sdk_dir} is already {asset['name']}, nothing to do")
      sys.exit(0)
  if installed is None and os.path.exists(sdk_dir):
      sys.exit(f"{sdk_dir} exists but was not installed by this recipe; move it aside first")

  print(f"downloading {asset['name']} ({asset['size'] // 1024} KiB)")
  os.makedirs(dest, exist_ok=True)
  with tempfile.TemporaryDirectory(dir=dest) as tmp:
      archive = os.path.join(tmp, asset["name"])
      with urllib.request.urlopen(asset["browser_download_url"]) as resp, open(archive, "wb") as out:
          shutil.copyfileobj(resp, out)
      with tarfile.open(archive) as tar:
          tar.extractall(tmp, filter="data")
      extracted = os.path.join(tmp, f"MacOSX{version}.sdk")
      if not os.path.isdir(extracted):
          sys.exit(f"{asset['name']} did not contain MacOSX{version}.sdk")
      with open(os.path.join(extracted, ".osxcross-open-sdk-asset"), "w") as f:
          f.write(asset["name"] + "\n")
      # Swap the old SDK out only once the new one is fully unpacked.
      if os.path.exists(sdk_dir):
          os.rename(sdk_dir, os.path.join(tmp, "old.sdk"))
      os.rename(extracted, sdk_dir)

  print(f"MacOSX {version} SDK ({release['tag_name']}) installed at {sdk_dir}")

# cross-compile the workspace for Intel and Apple silicon macOS
build sdk=(home_directory() / ".local/share/MacOSX.sdk"):
  #!/usr/bin/env bash
  set -euo pipefail
  if [ ! -d '{{ sdk }}' ]; then
    echo "no SDK at {{ sdk }}; run 'just download-sdk' first" >&2
    exit 1
  fi
  export SDKROOT='{{ sdk }}'
  # rustup ships rust-lld inside the toolchain, not on PATH.
  export PATH="$(rustc --print sysroot)/lib/rustlib/$(rustc -vV | sed -n 's/^host: //p')/bin:$PATH"
  export CARGO_TARGET_X86_64_APPLE_DARWIN_LINKER=rust-lld
  export CARGO_TARGET_AARCH64_APPLE_DARWIN_LINKER=rust-lld
  cargo build --target x86_64-apple-darwin
  cargo build --target aarch64-apple-darwin
  cargo build --target x86_64-apple-darwin --release
  cargo build --target aarch64-apple-darwin --release

# Copy the working tree and both debug binaries to ~/Downloads/macos_window_management
copy-to-mac host="ryan@localhost" port="22220": build
  #!/usr/bin/env bash
  set -euo pipefail
  stage=$(mktemp -d target/copy-to-mac.XXXXXXXX)
  trap 'rm -rf "$stage"' EXIT
  mkdir "$stage/bin"
  for arch in x86_64 aarch64; do
    ln "target/$arch-apple-darwin/debug/iwm" "$stage/bin/iwm-$arch"
  done
  rsync -a --exclude-from=.gitignore --exclude='.git' --exclude='.env*' \
    --exclude='.aws' --exclude='.codex' -e 'ssh -p {{ port }}' \
    ./ "$stage/bin" '{{ host }}:Downloads/macos_window_management/'
