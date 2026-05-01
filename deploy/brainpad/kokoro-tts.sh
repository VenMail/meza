#!/usr/bin/env bash
# Start Kokoro TTS (FastAPI CPU edition) as a Docker container.
#
# Exposes an OpenAI-compatible TTS endpoint at 127.0.0.1:9030.
# Nginx proxies /v1/tts/ → http://127.0.0.1:9030/ for external access.
#
# Usage:
#   bash kokoro-tts.sh          # start / ensure running
#   bash kokoro-tts.sh stop     # stop and remove container
#   bash kokoro-tts.sh logs     # tail logs

set -euo pipefail

CONTAINER="meza-kokoro-tts"
IMAGE="ghcr.io/remsky/kokoro-fastapi-cpu:latest"
PORT=9030

case "${1:-start}" in
  start)
    if docker ps --format '{{.Names}}' | grep -q "^${CONTAINER}$"; then
      echo "kokoro-tts already running"
      docker ps --filter "name=${CONTAINER}" --format "{{.Status}}"
      exit 0
    fi

    # Pull latest if not present
    docker pull "${IMAGE}" || true

    docker run -d \
      --name "${CONTAINER}" \
      --restart unless-stopped \
      --memory 2g \
      --memory-swap 3g \
      -p "127.0.0.1:${PORT}:8880" \
      -e "PYTHONUNBUFFERED=1" \
      "${IMAGE}"

    echo "kokoro-tts started on 127.0.0.1:${PORT}"

    # Quick health check
    sleep 5
    curl -sf "http://127.0.0.1:${PORT}/v1/models" | head -c 200 && echo
    ;;

  stop)
    docker stop "${CONTAINER}" 2>/dev/null && docker rm "${CONTAINER}" 2>/dev/null || true
    echo "kokoro-tts stopped"
    ;;

  logs)
    docker logs -f "${CONTAINER}"
    ;;

  *)
    echo "Usage: $0 [start|stop|logs]"
    exit 1
    ;;
esac
