# VKD3D-Proton for 64- and 32-bit programs, in lib/vkd3d-proton beside Wine's
# own DLLs. kalpa-run names that folder in WINEDLLPATH.
set -e
# The build tool's flags are for Linux programs.
unset CFLAGS CXXFLAGS LDFLAGS CPPFLAGS
root="$DESTDIR/opt/kalpa-proton/lib/vkd3d-proton"

# VKD3D-Proton throws away a game's saved shaders when its build number changes.
# It takes that from Git, which isn't here, and would fall back to one number
# for every build. So the number comes from the source, our patches included.
cd "$SRC"
stamp=$(find . -name .git -prune -o -type f -print0 | LC_ALL=C sort -z | xargs -0 sha256sum | sha256sum | cut -c1-16)
sed -i "s/fallback : '12345678'/fallback : '$stamp'/; s/fallback : '201401'/fallback : '3.0-$stamp'/" meson.build
[ "$(grep -c "fallback : .*$stamp" meson.build)" = 2 ] || { echo "meson.build no longer has the two version numbers"; exit 1; }
# Git would find a repository around the build folder, if there were one.
export GIT_DIR=/nonexistent

for arch in x86_64 i386; do
	case $arch in
		x86_64) t=x86_64-w64-mingw32 family=x86_64 cpu=x86_64 magic=0x8664 ;;
		i386) t=i686-w64-mingw32 family=x86 cpu=i686 magic=0x14c ;;
	esac
	b="$BUILD/$arch"
	mkdir -p "$b.lib"
	# Meson asks for libpthread, but the code and our C++ library use Windows'
	# threads. An empty one will do: a real use of it still fails to link.
	llvm-ar rcs "$b.lib/libpthread.a"
	cat > "$b.txt" <<-X
		[binaries]
		c = '$t-clang'
		cpp = '$t-clang++'
		ar = '$t-ar'
		strip = '$t-strip'
		windres = '$t-windres'
		widl = 'x86_64-w64-mingw32-widl'
		[built-in options]
		c_args = ['-ffile-prefix-map=/build=.']
		cpp_args = ['-ffile-prefix-map=/build=.']
		c_link_args = ['-L$b.lib']
		cpp_link_args = ['-L$b.lib']
		[properties]
		needs_exe_wrapper = true
		[host_machine]
		system = 'windows'
		cpu_family = '$family'
		cpu = '$cpu'
		endian = 'little'
	X
	meson setup "$b" "$SRC" --cross-file "$b.txt" --buildtype release --strip --wrap-mode nodownload \
		--prefix "$b/out" --bindir . --libdir lib
	grep -q "0x$stamp" "$b/vkd3d_build.h" 2>/dev/null || ninja -C "$b" vkd3d_build.h
	grep -q "0x$stamp" "$b/vkd3d_build.h" || { echo "the build number isn't the source's"; exit 1; }
	meson compile -C "$b" -j "$KALPA_JOBS"
	# To the build folder: only the DLLs marked below are packaged.
	env -u DESTDIR meson install -C "$b" --no-rebuild

	mkdir -p "$root/$arch-windows"
	for d in d3d12 d3d12core; do
		python3 -I - "$b/out/$d.dll" "$root/$arch-windows/$d.dll" $magic <<-'P'
			# Wine takes a DLL from WINEDLLPATH only with this mark, as winebuild --builtin leaves it.
			import struct, sys
			src, dst, machine = sys.argv[1:]
			d = bytearray(open(src, "rb").read())
			pe = struct.unpack_from("<I", d, 0x3c)[0]
			if pe < 0x60 or d[pe:pe + 4] != b"PE\0\0": sys.exit(f"{src}: no room for Wine's mark")
			if struct.unpack_from("<H", d, pe + 4)[0] != int(machine, 0): sys.exit(f"{src}: for the wrong CPU")
			d[0x40:0x60] = b"Wine builtin DLL".ljust(32, b"\0")
			open(dst, "wb").write(d)
		P
		# Only Windows' DLLs and each other: the C++ library is linked in.
		dlls=$(llvm-readobj --coff-imports "$root/$arch-windows/$d.dll" | sed -n 's/^ *Name: *//p' | sort -u)
		if echo "$dlls" | grep -iE '^(lib.*|.*pthread.*)\.dll$'; then echo "$arch $d.dll needs the DLLs above"; exit 1; fi
	done
done
