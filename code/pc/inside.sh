# What make.sh runs in its container: inside.sh <linux|windows>
set -eu
os=$1
export CARGO_TARGET_DIR=/target
rm -rf /b && mkdir /b && cd /src && tar cf - --exclude=./target . | tar xf - -C /b && cd /b
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
name=Kalpa-Code-$version-x86_64

if [ "$os" = linux ]; then
	export PKG_CONFIG_ALLOW_CROSS=1 PKG_CONFIG_PATH=/usr/lib/x86_64-linux-gnu/pkgconfig:/usr/share/pkgconfig PKG_CONFIG_SYSROOT_DIR=/ CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=x86_64-linux-gnu-gcc
	cargo build --release --locked -j"${JOBS:-4}" --target x86_64-unknown-linux-gnu
	rm -f /out/Kalpa-Code-*

	# The package. /usr/bin/kalpa-code leads to the program, which finds its files beside itself.
	d=/tmp/deb; rm -rf $d; mkdir -p $d/DEBIAN $d/opt/kalpa-code $d/usr/bin $d/usr/share/applications $d/usr/share/icons/hicolor/512x512/apps $d/usr/share/icons/hicolor/128x128/apps $d/usr/share/doc/kalpa-code
	cp /target/x86_64-unknown-linux-gnu/release/kalpa-code $d/opt/kalpa-code/
	cp -R assets $d/opt/kalpa-code/assets
	ln -s /opt/kalpa-code/kalpa-code $d/usr/bin/kalpa-code
	sed 's|@EXEC@|/usr/bin/kalpa-code|' pc/kalpa-code.desktop > $d/usr/share/applications/kalpa-code.desktop
	cp pc/icon.png $d/usr/share/icons/hicolor/512x512/apps/kalpa-code.png
	convert pc/icon.png -resize 128x128 $d/usr/share/icons/hicolor/128x128/apps/kalpa-code.png
	cp assets/THIRD-PARTY.md $d/usr/share/doc/kalpa-code/copyright
	cat > $d/DEBIAN/control <<-C
		Package: kalpa-code
		Version: $version
		Architecture: amd64
		Maintainer: Kalpa <https://kalpa.nimbusgo.space>
		Installed-Size: $(du -sk $d | cut -f1)
		Section: editors
		Priority: optional
		Homepage: https://kalpa.nimbusgo.space/code
		Depends: libc6 (>= 2.35), libgcc-s1, libxcb1, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0, libvulkan1
		Recommends: mesa-vulkan-drivers, xdg-utils, git
		Description: Native code editor with Claude Code built in
		 Written in Rust and drawn on the GPU. It has VS Code's shortcuts and runs
		 some of its extensions.
	C
	chmod -R u=rwX,go=rX $d
	dpkg-deb --root-owner-group -Zxz --build $d "/out/$name.deb" >/dev/null

	# The archive, for everyone else.
	t=/tmp/tar/kalpa-code-$version; rm -rf /tmp/tar; mkdir -p $t
	cp -R $d/opt/kalpa-code/. $t/
	cp pc/icon.png pc/kalpa-code.desktop pc/install.sh $t/
	chmod 755 $t/install.sh $t/kalpa-code
	tar -C /tmp/tar --owner=0 --group=0 -czf "/out/$name.tar.gz" kalpa-code-$version
else
	# The toolkit's shaders are compiled by a program of Microsoft's, so they come ready-made: see shaders/README.md.
	hlsl=$(cargo metadata --locked --format-version 1 --filter-platform x86_64-pc-windows-msvc | sed 's/.*"\([^"]*gpui_renderer_d3d11[^"]*\)\/Cargo.toml".*/\1/')/src/shaders.hlsl
	[ "$(sha256sum < "$hlsl" | cut -d' ' -f1)" = "$(cat pc/shaders/made-from)" ] || { echo "The toolkit's shaders changed. Make them again: code/pc/shaders/README.md" >&2; exit 1; }
	convert pc/icon.png -define icon:auto-resize=256,64,48,32,16 /tmp/icon.ico
	comma=$(echo "$version" | tr . ,),0
	cat > /tmp/app.rc <<-R
		1 ICON "/tmp/icon.ico"
		1 VERSIONINFO
		FILEVERSION $comma
		PRODUCTVERSION $comma
		BEGIN
		 BLOCK "StringFileInfo" BEGIN BLOCK "040904B0" BEGIN
		  VALUE "FileDescription", "Kalpa Code"
		  VALUE "ProductName", "Kalpa Code"
		  VALUE "FileVersion", "$version"
		  VALUE "ProductVersion", "$version"
		 END END
		 BLOCK "VarFileInfo" BEGIN VALUE "Translation", 0x409, 1200 END
		END
	R
	llvm-rc /no-preprocess /fo /tmp/app.res /tmp/app.rc
	# With the C runtime inside, nobody has to install Microsoft's first. The toolkit brings the manifest.
	export CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS='-C target-feature=+crt-static' XWIN_ACCEPT_LICENSE=1 GPUI_SHADERS_DIR=/b/pc/shaders KALPA_RESOURCES=/tmp/app.res
	cargo xwin build --release --locked -j"${JOBS:-4}" --target x86_64-pc-windows-msvc
	rm -f /out/Kalpa-Code-*
	w=/tmp/win; rm -rf $w; mkdir $w
	cp /target/x86_64-pc-windows-msvc/release/kalpa-code.exe $w/
	cp -R assets $w/assets
	cp /tmp/icon.ico $w/kalpa-code.ico
	makensis -V2 -DVERSION="$version" -DFROM=$w -DTO="/out/$name.exe" -DKB="$(du -sk $w | cut -f1)" pc/windows.nsi
fi
ls -la /out
