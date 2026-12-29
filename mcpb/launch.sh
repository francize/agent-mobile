#!/bin/sh
set -eu
helper=/Applications/AgentMobile.app/Contents/Helpers/agent-mobile
if [ ! -x "$helper" ]; then
  echo 'Install AgentMobile in /Applications and start mirroring first. See https://agentmobile.run/download/' >&2
  exit 1
fi
exec "$helper" mcp
