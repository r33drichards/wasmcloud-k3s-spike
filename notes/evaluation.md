# Evaluation: Wasmer Edge vs wasmCloud/k3s vs container-on-k3s

| Criterion | Wasmer Edge (current) | wasmCloud v2 on k3s | Native/WASIX container on k3s |
|---|---|---|---|
| External raw TCP 25565 | Alpha, enable-on-request, no reply yet | Yes since 2.14: service port publish, verified locally nc 25565->7777 | Yes: Service LoadBalancer/NodePort |
| UDP | Alpha, same ask | Declared only, cannot publish — no Bedrock | Yes |
| Long-lived process | Yes (Astra, keepalive hacks) | Service primitive, restart on crash | Yes, StatefulSet |
| Persistent volume | Yes, volume /data | PVC/hostPath -> wasi:filesystem preopen, pin replicas=1 | PVC direct |
| Programming model | WASIX POSIX-ish, std sockets/tokio | WASI 0.2 components, WIT, wstd async | Anything |
| Port cost Soulshale | Done locally, runs | Rewrite net/fs layer, ingress blocked | wasmer run in container or native build |
| Port cost Codex | Done, deployed 0.1.23 | Rewrite WASIX->wasip2, QuickJS risk | Containerize wasix shell |
| Scale to zero | Yes-ish | Host pods always on; components ms start | No |
| Ops burden | None | k3s + operator + NATS + registry | k3s only |
| Package size | >500MB ask pending | OCI component, 186MB untested | Image any size |
| Maturity | Edge alpha TCP | CNCF Incubating, v2.14 Dec 2026, fast churn | Boring |

Verdict updated 2026-12-18: wasmCloud/k3s is now a real Wasm option
for Soulshale (publish TCP 25565, PVC preopen, single-thread async is
main risk, no UDP/Bedrock). Container-on-k3s remains fallback.
