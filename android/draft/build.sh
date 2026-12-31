#!/bin/bash
# Builds draft.apk, the part that types into WeChat on the virtual screen. The app installs it.
# usage: build.sh          write ../draft.apk
#        build.sh --check  fail when the committed one is not what the source gives
#
# The key is thrown away. What the phone trusts is the digest of the whole file, and as the part
# keeps no data, the app replaces another build of it by removing that one first.
set -euo pipefail
cd "$(dirname "$0")"

api=36
tools=36.0.0
sdk="${ANDROID_HOME:-$HOME/Library/Android/sdk}"
android="$sdk/platforms/android-$api/android.jar"
bin="$sdk/build-tools/$tools"

if [[ ! -f "$android" || ! -x "$bin/apksigner" ]] || ! javac -version >/dev/null 2>&1; then
    echo "needs a JDK and the Android SDK with platforms;android-$api and build-tools;$tools" >&2
    # Nobody needs them to build the app: the file is committed.
    [[ "${1:-}" == "--check" ]] && exit 0
    exit 1
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/classes"
javac -Xlint:-options -source 8 -target 8 -encoding UTF-8 -bootclasspath "$android" \
    -cp "$bin/core-lambda-stubs.jar" -d "$work/classes" ./*.java
find "$work/classes" -name '*.class' | LC_ALL=C sort | xargs java -cp "$bin/lib/d8.jar" com.android.tools.r8.D8 \
    --release --min-api $api --lib "$android" --output "$work"
"$bin/aapt2" compile --dir res -o "$work/res.zip"
"$bin/aapt2" link -I "$android" --manifest AndroidManifest.xml -o "$work/draft.apk" "$work/res.zip"
zip -qjX "$work/draft.apk" "$work/classes.dex"

# Names and checksums of what is inside. The signature is outside of these.
inside() { unzip -v "$1" | awk 'length($7) == 8 { print $7, $8 }' | LC_ALL=C sort; }

if [[ "${1:-}" == "--check" ]]; then
    if [[ "$(inside "$work/draft.apk")" != "$(inside ../draft.apk)" ]]; then
        echo "android/draft.apk is not what android/draft gives. Run android/draft/build.sh" >&2
        exit 1
    fi
    exit 0
fi

"$bin/zipalign" -f 4 "$work/draft.apk" "$work/aligned.apk"
password=$(uuidgen)
keytool -genkeypair -alias draft -keyalg RSA -keysize 2048 -validity 10950 -keystore "$work/key.jks" \
    -storepass "$password" -keypass "$password" -dname CN=AgentMobile 2>/dev/null
"$bin/apksigner" sign --v1-signing-enabled false --ks "$work/key.jks" --ks-pass "pass:$password" --out "$work/signed.apk" "$work/aligned.apk"
cp "$work/signed.apk" ../draft.apk
