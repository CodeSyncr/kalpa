# Kalpa Proton (docs/kalpa-proton.md). The parts are built by `kalpa build`,
# from the recipes in recipes/compat, which hold each part's steps.
KALPA ?= ../out/kalpa
ARCH  ?= x86_64

.PHONY: all sources wine dxvk vkd3d-proton mono-gecko container check
all: wine dxvk vkd3d-proton mono-gecko

# The parts are submodules that an ordinary clone of Kalpa leaves out.
sources:
	git submodule update --init --checkout --depth 1 wine
	git submodule update --init --checkout --recursive --depth 1 dxvk vkd3d-proton

wine: sources
	cd .. && $(abspath $(KALPA)) build --arch $(ARCH) kalpa-wine

dxvk: sources
	cd .. && $(abspath $(KALPA)) build --arch $(ARCH) kalpa-dxvk

vkd3d-proton: sources
	cd .. && $(abspath $(KALPA)) build --arch $(ARCH) kalpa-vkd3d-proton

# .NET and web pages: the Wine project's own builds, not submodules (ADR-0050).
mono-gecko:
	cd .. && $(abspath $(KALPA)) build --arch $(ARCH) kalpa-wine-mono kalpa-wine-gecko

# The same image each time, from the packages the lock file pins.
# UPDATE=--update pins the newest built ones first.
container:
	cd .. && $(abspath $(KALPA)) container $(UPDATE) proton/container/kalpa-proton.toml

check:
	cd kalpa-run && cargo test --locked
