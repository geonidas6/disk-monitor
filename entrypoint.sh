#!/bin/sh
set -eu
mkdir -p /tmp/docker-config
if [ -d /builder-config ]; then cp -R /builder-config /tmp/docker-config/buildx; fi
exec disk-monitor
