#!/bin/bash
set -euo pipefail

# OpenAPC Web UI deployment script
# Builds the frontend and copies it to a deployment directory

BUILD_DIR="dist"
DEPLOY_DIR="${DEPLOY_DIR:-/var/www/openapc}"

if [[ -z "${DEPLOY_DIR}" || "${DEPLOY_DIR}" != /* || "${DEPLOY_DIR}" == "/" ]]; then
  echo "Refusing unsafe DEPLOY_DIR: ${DEPLOY_DIR:-<empty>}" >&2
  exit 1
fi

if [[ "${DEPLOY_DIR}" != */openapc && "${OPENAPC_ALLOW_CUSTOM_DEPLOY_DIR:-0}" != "1" ]]; then
  echo "Refusing to deploy outside a dedicated openapc directory: ${DEPLOY_DIR}" >&2
  echo "Set OPENAPC_ALLOW_CUSTOM_DEPLOY_DIR=1 only after verifying the target is safe." >&2
  exit 1
fi

echo "Building OpenAPC web UI..."
npm run build

echo "Deploying to ${DEPLOY_DIR}..."
sudo mkdir -p "${DEPLOY_DIR}"
sudo find "${DEPLOY_DIR}" -mindepth 1 -maxdepth 1 -exec rm -rf -- {} +
sudo cp -r "${BUILD_DIR}"/* "${DEPLOY_DIR}/"
sudo chown -R www-data:www-data "${DEPLOY_DIR}" 2>/dev/null || sudo chown -R root:root "${DEPLOY_DIR}"

echo "Deployed successfully to ${DEPLOY_DIR}"
echo ""
echo "Example nginx configuration:"
echo ""
echo "  server {"
echo "    listen 80;"
echo "    server_name ups.example.com;"
echo "    root ${DEPLOY_DIR};"
echo "    index index.html;"
echo ""
echo "    location / {"
echo "      try_files \$uri \$uri/ /index.html;"
echo "    }"
echo ""
echo "    location /api/ {"
echo "      proxy_pass http://127.0.0.1:6547;"
echo "      proxy_http_version 1.1;"
echo "      proxy_set_header Host \$host;"
echo "      proxy_set_header X-Real-IP \$remote_addr;"
echo "    }"
echo "  }"
