#!/bin/bash
# Tests of the phone program that need a JDK, but no Android SDK and no phone.
set -euo pipefail
cd "$(dirname "$0")"

if ! javac -version >/dev/null 2>&1; then
    echo "skipped the tests of the phone program: no JDK"
    exit 0
fi
classes=$(mktemp -d)
trap 'rm -rf "$classes"' EXIT
find test -name '*.java' | xargs javac -encoding UTF-8 -d "$classes" src/agentmobile/{Input,Screen}.java
java -cp "$classes" agentmobile.InputTest
