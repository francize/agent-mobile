#!/bin/bash
# Explicit, per-phone developer opt-in. Build and sign locally. Never change the default IME.
set -euo pipefail
cd "$(dirname "$0")"
pkg=run.agentmobile.draft
pin=/data/local/tmp/agentmobile-draft.sha256
mac=02:41:4D:44:52:46
if [[ "${1:-}" == remove ]]; then
    adb shell rm -f "$pin"
    adb shell cmd companiondevice disassociate 0 com.android.shell "$mac"
    adb uninstall "$pkg"
    exit
fi
[[ "${1:-}" == install ]] || { echo 'usage: setup.sh install|remove'; exit 1; }
[[ $(adb shell getprop ro.build.version.sdk) -ge 36 && $(adb shell am get-current-user) == 0 ]]
[[ -z $(adb shell pm path "$pkg" || true) ]] || { echo 'Package already installed. Check before removing.'; exit 1; }
sdk="${ANDROID_HOME:-$HOME/Library/Android/sdk}"
export PATH="$sdk/build-tools/36.0.0:$PATH"
api="$sdk/platforms/android-36/android.jar"
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
mkdir "$dir/classes"
javac -Xlint:-options -source 8 -target 8 -bootclasspath "$api" -cp "$sdk/build-tools/36.0.0/core-lambda-stubs.jar" -d "$dir/classes" ./*.java
d8 --release --min-api 36 --lib "$api" --output "$dir" "$dir/classes/run/agentmobile/draft/"*.class
aapt2 compile --dir res -o "$dir/res.zip"
aapt2 link -I "$api" --manifest AndroidManifest.xml -o "$dir/draft.apk" "$dir/res.zip"
zip -qj "$dir/draft.apk" "$dir/classes.dex"
zipalign -f 4 "$dir/draft.apk" "$dir/aligned.apk"
keytool -genkeypair -alias draft -keyalg RSA -keysize 2048 -validity 3650 -keystore "$dir/local.jks" \
    -storepass local-draft -keypass local-draft -dname CN=AgentMobile
apksigner sign --ks "$dir/local.jks" --ks-pass pass:local-draft --out "$dir/signed.apk" "$dir/aligned.apk"
adb install "$dir/signed.apk"
digest=$(shasum -a 256 "$dir/signed.apk" | cut -d ' ' -f1)
adb shell "umask 077; echo '$digest' > $pin"
adb shell cmd companiondevice associate 0 com.android.shell "$mac" android.app.role.COMPANION_DEVICE_APP_STREAMING true
