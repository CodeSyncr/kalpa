# Builds Wine for Kalpa Proton: 64-bit Linux code, and Windows code for 32- and
# 64-bit programs (the new WoW64, so no 32-bit Linux libraries). kalpa-wine's
# recipe runs this; it works by hand on Linux too:
#   make -f wine.mk WINE_SRC=../../../proton/wine OBJ=out/wine VK_XML=vk.xml VIDEO_XML=video.xml
PREFIX    ?= /opt/kalpa-proton
WINE_SRC  ?= wine
OBJ       ?= out/wine
DESTDIR   ?=
JOBS      ?= $(shell nproc)
# Vulkan's specification, of the version dlls/winevulkan/make_vulkan names
VK_XML    ?=
VIDEO_XML ?=

# Named --with options make configure fail when a library is missing, instead of
# quietly building a Wine without sound, say.
# OpenGL isn't named: that asks for libGL (GLX), which Kalpa's Mesa leaves out.
# Wine uses EGL, and build.sh checks that it was found.
WINE_CONFIGURE = \
	--prefix=$(PREFIX) --libdir=$(PREFIX)/lib \
	--enable-archs=i386,x86_64 --with-mingw=llvm-mingw --disable-tests \
	--with-x --with-xcursor --with-xfixes --with-xinput --with-xinput2 --with-xrandr --with-xrender --with-xshape --with-xshm \
	--with-wayland --with-vulkan --with-freetype --with-fontconfig \
	--with-alsa --with-pulse --with-gstreamer --with-ffmpeg --with-dbus --with-udev --with-gnutls --with-sdl \
	--without-capi --without-cups --without-gettext --without-gettextpo --without-gphoto --without-gssapi \
	--without-hwloc --without-krb5 --without-netapi --without-opencl --without-oss --without-pcap --without-pcsclite \
	--without-piper --without-sane --without-unwind --without-usb --without-v4l2 --without-vosk \
	--without-xcomposite --without-xinerama --without-xxf86vm

# Windows code: no debug data, and Clang's own support library. winegcc calls
# clang itself, not mingw-w64's wrapper, and would ask for GCC's libgcc.
WINE_ENV = CROSSCFLAGS="-O2 -ffile-prefix-map=/build=." CROSSLDFLAGS="-rtlib=compiler-rt"

.PHONY: configured all install
configured: $(OBJ)/.configured
all: $(OBJ)/.built

# Valve's tree leaves out what its scripts generate. The Vulkan files are given
# to the script so that it doesn't download them.
$(OBJ)/.generated:
	@test -f "$(VK_XML)" && test -f "$(VIDEO_XML)" || { echo "wine.mk: set VK_XML and VIDEO_XML" >&2; exit 1; }
	@test -f "$(WINE_SRC)/configure.ac" || { echo "wine.mk: no Wine in $(WINE_SRC): git submodule update --init proton/wine" >&2; exit 1; }
	mkdir -p $(OBJ)
	cd $(WINE_SRC) && tools/make_requests
	cd $(WINE_SRC) && tools/make_specfiles
	cd $(WINE_SRC) && dlls/winevulkan/make_vulkan -x $(abspath $(VK_XML)) -X $(abspath $(VIDEO_XML))
	cd $(WINE_SRC) && autoreconf -if && rm -rf autom4te.cache
	touch $@

$(OBJ)/.configured: $(OBJ)/.generated
	cd $(OBJ) && $(WINE_ENV) $(abspath $(WINE_SRC))/configure $(WINE_CONFIGURE)
	touch $@

$(OBJ)/.built: $(OBJ)/.configured
	$(MAKE) -C $(OBJ) -j$(JOBS)
	touch $@

install: $(OBJ)/.built
	$(MAKE) -C $(OBJ) DESTDIR=$(DESTDIR) install-lib
