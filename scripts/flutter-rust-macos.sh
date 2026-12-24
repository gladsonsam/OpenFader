#!/bin/bash
# Xcode build phase: build the real engine, bundle it before app signing.
set -euo pipefail
repo_root="$(cd "$(dirname "$0")/.." && pwd)"
export PATH="$HOME/.cargo/bin:$PATH"
export CARGO_TARGET_DIR="$repo_root/target"
profile=debug
cargo_profile=dev
if [[ "$CONFIGURATION" != Debug* ]]; then
  profile=release
  cargo_profile=release
fi
mac_sdk="$(xcrun --sdk macosx --show-sdk-path)"
libraries=()
targets=()
for arch in $ARCHS; do
  case "$arch" in
    arm64) target=aarch64-apple-darwin ;;
    x86_64) target=x86_64-apple-darwin ;;
    *) echo "Unsupported macOS architecture: $arch" >&2; exit 1 ;;
  esac
  env SDKROOT="$mac_sdk" MACOSX_DEPLOYMENT_TARGET=11.0 cargo build --locked \
    --manifest-path "$repo_root/Cargo.toml" -p openfader-flutter-bridge \
    -p openfader-audio -p openfader-plugins -p openfader-serve -p openfader-cli --lib \
    --bin openfader-capture-helper --bin openfader-plugin-host --bin openfader-serve --bin openfader-cli \
    --target "$target" --profile "$cargo_profile"
  libraries+=("$CARGO_TARGET_DIR/$target/$profile/libopenfader_flutter_bridge.dylib")
  targets+=("$target")
done
frameworks="$TARGET_BUILD_DIR/$FRAMEWORKS_FOLDER_PATH"
mkdir -p "$frameworks"
library="$frameworks/libopenfader_flutter_bridge.dylib"
xcrun lipo -create "${libraries[@]}" -output "$library"
xcrun install_name_tool -id '@rpath/libopenfader_flutter_bridge.dylib' "$library"
/usr/bin/codesign --force --sign "${EXPANDED_CODE_SIGN_IDENTITY:--}" "$library"

mkdir -p "$TARGET_BUILD_DIR/$CONTENTS_FOLDER_PATH/MacOS"
for executable in openfader-capture-helper openfader-plugin-host openfader-serve openfader-cli; do
  binaries=()
  for target in "${targets[@]}"; do
    binaries+=("$CARGO_TARGET_DIR/$target/$profile/$executable")
  done
  helper="$TARGET_BUILD_DIR/$CONTENTS_FOLDER_PATH/MacOS/$executable"
  xcrun lipo -create "${binaries[@]}" -output "$helper"
  if [ "$CODE_SIGNING_ALLOWED" = YES ]; then
    entitlements=Host
    # Plugins are signed by their makers, so this program alone may load them.
    if [ "$executable" = openfader-plugin-host ]; then entitlements=PluginHost; fi
    /usr/bin/codesign --force --sign "${EXPANDED_CODE_SIGN_IDENTITY:--}" --options runtime --entitlements "$PROJECT_DIR/Runner/$entitlements.entitlements" "$helper"
  fi
done

# Written by scripts/licences.py.
resources="$TARGET_BUILD_DIR/$UNLOCALIZED_RESOURCES_FOLDER_PATH"
mkdir -p "$resources"
cp "$repo_root/app/assets/licences/licences.txt" "$resources/licences.txt"

# Build web before invoking the native Flutter build: nesting Flutter here
# would deadlock on its startup lock. CI prepares this bundle automatically.
web_source="$repo_root/app/build/web"
web_destination="$TARGET_BUILD_DIR/$UNLOCALIZED_RESOURCES_FOLDER_PATH/web"
if [[ -f "$web_source/index.html" && -f "$web_source/flutter_bootstrap.js" ]]; then
  mkdir -p "$(dirname "$web_destination")"
  rm -rf "$web_destination"
  ditto "$web_source" "$web_destination"
else
  rm -rf "$web_destination"
  mkdir -p "$web_destination"
  echo "Browser hosting unavailable: run flutter build web --release --no-web-resources-cdn before building macOS."
fi
