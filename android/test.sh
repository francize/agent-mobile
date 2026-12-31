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
tested=(AppNames Automation BaseMessage Calm DraftView Field IdleWindow Input Label Patience Role Rotation Scene SceneWriter Screen TreeError TreeMessage
    TreeReader Typing Walk Words)
find test -name '*.java' | xargs javac -encoding UTF-8 -d "$classes" $(printf "src/agentmobile/%s.java " "${tested[@]}")
for test in AppNamesTest IdleWindowTest InputTest ReadingTest TypingTest TreeReaderTest; do java -cp "$classes" "agentmobile.$test"; done
