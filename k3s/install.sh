#!/usr/bin/env bash
# Run on a real Linux node/VM (not Muse sandbox). Review before running.
set -euo pipefail
curl -sfL https://get.k3s.io | sh -
mkdir -p ~/.kube
sudo cp /etc/rancher/k3s/k3s.yaml ~/.kube/config
sudo chown "$USER" ~/.kube/config
kubectl cluster-info
helm install wasmcloud --version 2.14.0 oci://ghcr.io/wasmcloud/charts/runtime-operator \
  --namespace wasmcloud --create-namespace \
  -f "$(dirname "$0")/values.yaml"
kubectl rollout status deploy -l app.kubernetes.io/instance=wasmcloud -n wasmcloud
kubectl get pods -n wasmcloud
