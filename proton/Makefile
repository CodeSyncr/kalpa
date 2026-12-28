# Kalpa Proton (docs/kalpa-proton.md). The parts are built by `kalpa build`,
# from the recipes in recipes/compat, which hold each part's steps.
KALPA ?= ../out/kalpa
ARCH  ?= x86_64

.PHONY: all sources wine dxvk check
all: wine dxvk

# The parts are submodules that an ordinary clone of Kalpa leaves out.
sources:
	git submodule update --init --checkout --depth 1 wine
	git submodule update --init --checkout --recursive --depth 1 dxvk

wine: sources
	cd .. && $(abspath $(KALPA)) build --arch $(ARCH) kalpa-wine

dxvk: sources
	cd .. && $(abspath $(KALPA)) build --arch $(ARCH) kalpa-dxvk

check:
	cd kalpa-run && cargo test --locked
