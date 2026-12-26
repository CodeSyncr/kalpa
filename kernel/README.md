# kernel

Config fragments merged onto upstream defconfigs by the kernel recipes (recipes/core/kernel):
`common.config` for every kernel, then `pc.config`, `arm64.config` or `rpi5.config`.
`handheld.config` (gaming handhelds' controls, power and fans) goes into the PC kernel: one x86_64 kernel serves both.
Image definitions name the fragments they expect; `kalpa compose` checks the kernel was built from them.

Patches on top of upstream live with the recipe, in `recipes/core/kernel/linux/patches/`. Each says why
it is there and when to drop it:

- `bluetooth-le-read-conn-interval.patch`: 7.3 misreads the reply to LE Read Connection Interval
  (Bluetooth 6's Shorter Connection Intervals) and fails the setup of any controller that has the
  feature, including BlueZ's emulated ones. The fix is from bluetooth-next; drop it once a 7.3 stable
  release has it.
