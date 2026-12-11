#!/usr/bin/env bash
# Builds `alike` for Apple silicon and Intel Macs as one universal binary, and
# packs it for a release: target/alike-release/alike-<version>-macos.tar.gz and
# its .sha256. Prints the archive's path. Run on macOS (`lipo`, `codesign`).
set -euo pipefail

cd "$(dirname "$0")/../.."
version="$(cargo pkgid -p alike | sed 's/.*[#@]//')"
out=target/alike-release
targets=(aarch64-apple-darwin x86_64-apple-darwin)

for target in "${targets[@]}"; do
  rustup target add "$target" >&2
  cargo build --release --locked -p alike --target "$target" >&2
done

rm -rf "$out"
mkdir -p "$out"
binaries=()
for target in "${targets[@]}"; do
  binaries+=("target/$target/release/alike")
done
lipo -create -output "$out/alike" "${binaries[@]}"
# Apple silicon runs only signed code. An ad-hoc signature is enough for a
# program installed from the command line: no quarantine, so no Gatekeeper.
codesign --force --sign - "$out/alike"

reported="$("$out/alike" --version)"
if [ "$reported" != "alike $version" ]; then
  echo "built alike reports \"$reported\", expected \"alike $version\"" >&2
  exit 1
fi

archive="alike-$version-macos.tar.gz"
tar -czf "$out/$archive" -C "$out" alike
(cd "$out" && shasum -a 256 "$archive" > "$archive.sha256")
echo "$out/$archive"
