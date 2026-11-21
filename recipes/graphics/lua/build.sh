# Lua ships a plain Makefile with no shared library or pkg-config file; build both.
cd "$SRC/src"
v=5.4
objs="lapi.o lcode.o lctype.o ldebug.o ldo.o ldump.o lfunc.o lgc.o llex.o lmem.o lobject.o lopcodes.o lparser.o lstate.o lstring.o ltable.o ltm.o lundump.o lvm.o lzio.o lauxlib.o lbaselib.o lcorolib.o ldblib.o liolib.o lmathlib.o loadlib.o loslib.o lstrlib.o ltablib.o lutf8lib.o linit.o"
make -j"$KALPA_JOBS" MYCFLAGS="$CFLAGS -fPIC -DLUA_COMPAT_5_3 -DLUA_USE_LINUX" MYLIBS="-ldl" $objs lua.o luac.o
cc -shared -Wl,-soname,liblua.so.$v -o liblua.so.$KALPA_VERSION $objs -lm -ldl
cc -o lua lua.o liblua.so.$KALPA_VERSION -lm -ldl
cc -o luac luac.o $objs -lm -ldl
install -Dm755 lua "$DESTDIR/usr/bin/lua$v"; ln -s lua$v "$DESTDIR/usr/bin/lua"
install -Dm755 luac "$DESTDIR/usr/bin/luac$v"
install -Dm755 liblua.so.$KALPA_VERSION "$DESTDIR/usr/lib/liblua.so.$KALPA_VERSION"
ln -s liblua.so.$KALPA_VERSION "$DESTDIR/usr/lib/liblua.so.$v"
ln -s liblua.so.$KALPA_VERSION "$DESTDIR/usr/lib/liblua$v.so"
ln -s liblua.so.$KALPA_VERSION "$DESTDIR/usr/lib/liblua.so"
mkdir -p "$DESTDIR/usr/include/lua$v" "$DESTDIR/usr/lib/pkgconfig"
cp lua.h luaconf.h lualib.h lauxlib.h lua.hpp "$DESTDIR/usr/include/lua$v/"
cat > "$DESTDIR/usr/lib/pkgconfig/lua$v.pc" <<EOF
prefix=/usr
libdir=\${prefix}/lib
includedir=\${prefix}/include/lua$v
Name: Lua
Description: Lua language engine
Version: $KALPA_VERSION
Libs: -L\${libdir} -llua$v
Libs.private: -lm -ldl
Cflags: -I\${includedir}
EOF
ln -s lua$v.pc "$DESTDIR/usr/lib/pkgconfig/lua54.pc"
ln -s lua$v.pc "$DESTDIR/usr/lib/pkgconfig/lua-$v.pc"
