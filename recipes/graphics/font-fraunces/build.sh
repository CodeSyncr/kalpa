# Fonts are installed from the upstream release files (ADR-0016): the
# variable font only, upright.
mkdir -p "$DESTDIR/usr/share/fonts/fraunces" "$DESTDIR/usr/share/licenses/$KALPA_NAME"
cp /build/extra/OFL.txt "$DESTDIR/usr/share/licenses/$KALPA_NAME/OFL.txt"
cd "$SRC"
python3 - "$DESTDIR/usr/share/fonts/fraunces" <<'PY'
import os, sys, zipfile
z = zipfile.ZipFile([f for f in os.listdir(".") if f.endswith(".zip")][0])
n = 0
for name in z.namelist():
    base = os.path.basename(name)
    if base.startswith("Fraunces[") and base.endswith(".ttf") and "/static/" not in name and "Web" not in name:
        open(os.path.join(sys.argv[1], "Fraunces-Variable.ttf"), "wb").write(z.read(name)); n += 1
if n != 1:
    sys.exit("expected one variable font, found %d" % n)
PY
