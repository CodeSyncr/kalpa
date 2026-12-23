# A static program with no C library (anuvad/dyld/.cargo/config.toml has its
# flags). That file links with rust-lld, as a Mac's Rust has it; Kalpa's Rust
# is built without one, so the lld package's ld.lld links it here.
host=$(rustc -vV | sed -n 's/^host: //p')
export "CARGO_TARGET_$(echo "$host" | tr 'a-z-' 'A-Z_')_LINKER=ld.lld"
# RUSTFLAGS would replace that file's flags; the build's path remapping goes
# through --config instead, which adds to them.
remap=${RUSTFLAGS:-}
unset RUSTFLAGS
cargo build --release --locked --offline --target "$host" -j"$KALPA_JOBS" \
  --config "target.$host.rustflags=['$remap']"
exe="target/$host/release/anuvad-dyld"
# A fixed-address executable (ELF type 2), never a position-independent one:
# nothing would relocate it.
[ "$(od -An -tx2 -j16 -N2 "$exe" | tr -d ' ')" = 0002 ] || { echo "anuvad-dyld isn't a fixed-address executable" >&2; exit 1; }
install -Dm755 "$exe" "$DESTDIR/usr/lib/anuvad/dyld"

# ./program: the kernel hands Mach-O programs for this CPU, and fat ones (up
# to 15 slices; Java's class files share the magic but never have so few),
# to dyld. systemd-binfmt registers these at boot.
case $(uname -m) in
  aarch64) cpu='\x0c\x00\x00\x01' ;;
  x86_64)  cpu='\x07\x00\x00\x01' ;;
esac
mkdir -p "$DESTDIR/usr/lib/binfmt.d"
printf '%s\n' \
  '# Mac programs run through Anuvad (ADR-A003).' \
  ":anuvad-macho:M::\xcf\xfa\xed\xfe$cpu::/usr/lib/anuvad/dyld:" \
  ':anuvad-fat:M::\xca\xfe\xba\xbe\x00\x00\x00\x00:\xff\xff\xff\xff\xff\xff\xff\xf0:/usr/lib/anuvad/dyld:' \
  > "$DESTDIR/usr/lib/binfmt.d/anuvad.conf"
