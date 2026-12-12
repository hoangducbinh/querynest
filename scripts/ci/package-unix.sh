#!/usr/bin/env bash
# Preserve executable permissions and macOS bundle structure inside Actions ZIPs.
set -euo pipefail

build_target="${1:?Usage: package-unix.sh TARGET ARTIFACT_NAME}"
artifact_name="${2:?Usage: package-unix.sh TARGET ARTIFACT_NAME}"
binary="target/$build_target/release/max-learning"
[[ -x "$binary" ]] || { echo "Missing executable: $binary" >&2; exit 1; }

stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
mkdir -p dist

case "$build_target" in
  aarch64-apple-darwin|x86_64-apple-darwin)
    app="$stage/Max Learning.app"
    mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
    cp "$binary" "$app/Contents/MacOS/max-learning"
    cp assets/app-icon.icns "$app/Contents/Resources/AppIcon.icns"
    version="$(cargo +stable metadata --no-deps --format-version 1 | python3 -c 'import json, sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"] == "max-learning"))')"
    cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key><string>max-learning</string>
  <key>CFBundleIdentifier</key><string>com.querynest.desktop</string>
  <key>CFBundleName</key><string>Max Learning</string>
  <key>CFBundleIconFile</key><string>AppIcon.icns</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
    plutil -lint "$app/Contents/Info.plist"
    # Ad-hoc signing makes a consistent bundle; this is not Developer ID signing.
    codesign --force --sign - "$app"
    codesign --verify --deep --strict "$app"
    COPYFILE_DISABLE=1 tar -czf "dist/$artifact_name.tar.gz" -C "$stage" 'Max Learning.app'
    ;;
  x86_64-unknown-linux-gnu)
    cp "$binary" "$stage/max-learning"
    chmod +x "$stage/max-learning"
    # Fail packaging when a required runtime library is missing on the runner.
    ldd "$binary" | tee "$stage/runtime-libraries.txt"
    if grep -q 'not found' "$stage/runtime-libraries.txt"; then
      echo 'A Linux runtime library is missing.' >&2
      exit 1
    fi
    tar -czf "dist/$artifact_name.tar.gz" -C "$stage" max-learning runtime-libraries.txt
    ;;
  *) echo "Unsupported target: $build_target" >&2; exit 1 ;;
esac

if [[ "$build_target" == *apple-darwin ]]; then
  (cd dist && shasum -a 256 "$artifact_name.tar.gz" > SHA256SUMS.txt)
else
  (cd dist && sha256sum "$artifact_name.tar.gz" > SHA256SUMS.txt)
fi
