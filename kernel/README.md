# kernel

Config fragments merged onto upstream defconfigs by the kernel recipes (recipes/core/kernel):
`common.config` for every kernel, then `pc.config`, `arm64.config` or `rpi5.config`.
Image definitions name the fragments they expect; `kalpa compose` checks the kernel was built from them.
