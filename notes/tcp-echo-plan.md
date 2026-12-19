# TCP echo plan / ingress proof

Built: tcp-echo/ service-leet (service, binds 0.0.0.0:7777 virtual
loopback) + http-api component proxying HTTP -> 127.0.0.1:7777.
wash dev verified locally HTTP 8000.

On k3s:
1. wash oci push ghcr.io/r33drichards/tcp-echo-http:0.1.0 http_api.wasm
   wash oci push ghcr.io/r33drichards/tcp-echo-service:0.1.0 service-leet.wasm
2. WorkloadDeployment with service + component (check CRD schema for
   service field name in 2.14.0; template README in tcp-echo/).
3. curl NodePort HTTP -> leet transform proves service loopback.
4. Publish test (2.14+): service ports [{name: leet, port: 7777,
   publish: 25565}], chart networking.publishPorts + operator
   publishedPortRanges grant, Service LB 25565 -> host pod.
   External: printf 'Hello World\n' | nc <node> 25565 -> H3110 W0r1d.
   Local wash dev equivalent verified 2026-12-18.
5. Soulshale: service bind/publish 25565, status ping + join.
