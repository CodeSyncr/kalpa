# Fonts are installed from the upstream release files (ADR-0016).
mkdir -p "$DESTDIR/usr/share/fonts/noto" "$DESTDIR/usr/share/licenses/$KALPA_NAME"
cd "$SRC"
python3 - "$DESTDIR/usr/share/fonts/noto" "$DESTDIR/usr/share/licenses/$KALPA_NAME" <<'EOF'
import fnmatch, os, sys, zipfile
fonts, lics = sys.argv[1], sys.argv[2]
z = zipfile.ZipFile([f for f in os.listdir(".") if f.endswith(".zip")][0])
n = 0
for name in z.namelist():
    base = os.path.basename(name)
    if not base:
        continue
    if any(fnmatch.fnmatch(name, g) for g in ['NotoSansCJK-Regular.ttc', 'NotoSansCJK-Bold.ttc']):
        open(os.path.join(fonts, base), "wb").write(z.read(name)); n += 1
    elif any(fnmatch.fnmatch(base, g) for g in ['LICENSE']):
        open(os.path.join(lics, base), "wb").write(z.read(name))
if n == 0:
    sys.exit("no font files matched")
print("installed", n, "font files")
EOF

