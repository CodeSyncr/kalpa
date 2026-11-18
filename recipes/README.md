# recipes

One directory per component: `recipes/<group>/<name>/recipe.toml` plus an optional `patches/` folder and, for `system = "custom"`, a build script. Every folder between `recipes/` and the recipe is a group, so `recipes/core/toolchain/gcc` is in `@core` and `@toolchain`. Format: CLAUDE.md §6.1. Check one with `kalpa check`.
