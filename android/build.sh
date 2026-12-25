#!/bin/bash
# Builds agent-mobile.jar, the program that runs on an Android phone.
# usage: build.sh          write the jar next to this script
#        build.sh --check  fail when the committed jar is not what the source gives
set -euo pipefail
cd "$(dirname "$0")"

# The same bytes need the same tools.
api=36
tools=36.0.0
sdk="${ANDROID_HOME:-$HOME/Library/Android/sdk}"
android="$sdk/platforms/android-$api/android.jar"
d8="$sdk/build-tools/$tools/lib/d8.jar"
stubs="$sdk/build-tools/$tools/core-lambda-stubs.jar"

if [[ ! -f "$android" || ! -f "$d8" ]] || ! javac -version >/dev/null 2>&1; then
    echo "needs a JDK and the Android SDK with platforms;android-$api and build-tools;$tools" >&2
    # Nobody needs them to build the app: the jar is committed.
    [[ "${1:-}" == "--check" ]] && exit 0
    exit 1
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/classes"
javac -Xlint:-options -source 8 -target 8 -encoding UTF-8 -bootclasspath "$android" -cp "$stubs" \
    -d "$work/classes" src/agentmobile/*.java
find "$work/classes" -name '*.class' | LC_ALL=C sort | xargs java -cp "$d8" com.android.tools.r8.D8 \
    --release --min-api 26 --lib "$android" --output "$work/agent-mobile.jar"

if [[ "${1:-}" != "--check" ]]; then
    cp "$work/agent-mobile.jar" agent-mobile.jar
elif ! cmp -s "$work/agent-mobile.jar" agent-mobile.jar; then
    echo "android/agent-mobile.jar is not what android/src gives. Run android/build.sh" >&2
    exit 1
fi
