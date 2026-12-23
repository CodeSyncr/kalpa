package main

import (
	"errors"
	"flag"
	"fmt"
	"io"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"
	"time"

	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/image"
)

// cmdAnuvadTest: Mac disk images on Kalpa itself (ANUVAD.md A0, ADR-0031).
// Each image goes from this computer into the VM's Downloads folder. The
// first opens from Files the way a person would (selected, then Return);
// every image is then checked as the session's user: the FUSE mount, its
// contents against Anuvad's direct reading of the image, read-only, and
// eject.
func cmdAnuvadTest(args []string, stdout, stderr io.Writer) error {
	fs := flag.NewFlagSet("anuvadtest", flag.ContinueOnError)
	password := fs.String("password", "kalpa", "root password for the test image")
	noCompose := fs.Bool("no-compose", false, "use the image composed by the last run")
	pos, err := parse(fs, args)
	if err != nil {
		return err
	}
	if len(pos) < 2 {
		return errors.New("usage: kalpa anuvadtest [--no-compose] aarch64|pc IMAGE.dmg...")
	}
	root, err := repoRoot()
	if err != nil {
		return err
	}
	im, err := image.Load(filepath.Join(root, imagePath(pos[0])))
	if err != nil {
		return err
	}
	native := runtime.GOOS == "darwin"
	if native && im.Arch != "aarch64" {
		return errors.New("on a Mac, the Anuvad test runs the aarch64 image")
	}
	dmgs := map[string]string{}
	var names []string
	for _, p := range pos[1:] {
		if _, err := os.Stat(p); err != nil {
			return err
		}
		n := filepath.Base(p)
		if strings.ContainsAny(n, "'/\\ ") {
			return fmt.Errorf("%s: name the image without spaces or quotes", n)
		}
		dmgs[n] = p
		names = append(names, n)
	}
	work := filepath.Join(outDir(root), "work", "anuvadtest-"+im.Name)
	if native {
		work = filepath.Join(root, "out", "work", "anuvadtest-"+im.Name)
	}
	serial := map[string]string{"x86_64": "ttyS0", "aarch64": "ttyAMA0"}[im.Arch]
	g := &gate{tag: "anuvadtest", root: root, im: im, arg: pos[0], password: *password, out: stdout,
		work: work, native: native, mem: "3072",
		cmdline: "console=" + serial + ",,115200 systemd.setenv=KALPA_SCALE=1.5"}
	g.disk = filepath.Join(g.work, "disk.raw")
	os.RemoveAll(g.work)
	if err := os.MkdirAll(g.work, 0o755); err != nil {
		return err
	}
	t := &gate4{gate: g, mon: filepath.Join(g.work, "monitor.sock")}
	g.qemuExtra = []string{
		"-device", "virtio-gpu-pci,xres=1920,yres=1200",
		"-device", "qemu-xhci", "-device", "usb-kbd", "-device", "usb-tablet",
		"-monitor", "unix:" + t.mon + ",server=on,wait=off",
	}

	// The images, served on this computer's loopback; QEMU's user network
	// reaches it from the VM as 10.0.2.2.
	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		return err
	}
	srv := &http.Server{Handler: http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		p, ok := dmgs[strings.TrimPrefix(r.URL.Path, "/")]
		if !ok {
			http.NotFound(w, r)
			return
		}
		http.ServeFile(w, r, p)
	})}
	go srv.Serve(ln)
	defer srv.Close()
	port := ln.Addr().(*net.TCPAddr).Port

	start := time.Now()
	err = t.anuvad(!*noCompose, port, names, dmgs)
	if err == nil && len(t.failed) > 0 {
		err = fmt.Errorf("%d checks failed", len(t.failed))
	}
	g.logf("\n==== Anuvad on %s: %s in %s", im.Name, map[bool]string{true: "PASS", false: "FAIL"}[err == nil], time.Since(start).Round(time.Second))
	for _, r := range g.results {
		g.logf("  %s", r)
	}
	g.logf("  files in %s", g.work)
	return err
}

func (t *gate4) anuvad(compose bool, port int, names []string, dmgs map[string]string) error {
	if compose {
		if err := t.kalpa("compose", t.arg, "--root-password", t.password,
			"--add", "@desktop,kalpa-test-autologin,kalpa-test-firstboot,python,grim"); err != nil {
			return fmt.Errorf("compose: %w", err)
		}
	}
	rel := filepath.Join("images", t.im.Name, t.im.Name+".raw")
	if t.native {
		if err := exportTo(t.root, rel, t.disk); err != nil {
			return err
		}
	} else if err := copySparse(filepath.Join(outDir(t.root), rel), t.disk); err != nil {
		return err
	}
	fi, err := os.Stat(t.disk)
	if err != nil {
		return err
	}
	if err := os.Truncate(t.disk, fi.Size()+16<<30); err != nil {
		return err
	}
	v, err := t.boot()
	if err != nil {
		return err
	}
	if _, err := v.login(); err != nil {
		return err
	}
	t.anuvadChecks(v, port, names, dmgs)
	io.WriteString(v.in, "poweroff\n")
	return v.waitExit(5 * time.Minute)
}

func (t *gate4) anuvadChecks(v *vm, port int, names []string, dmgs map[string]string) {
	out, _ := v.sh("stat -c '%a %U' /usr/bin/fusermount3; anuvad --version", time.Minute)
	if !strings.Contains(out, "4755 root") || !strings.Contains(out, "anuvad ") {
		t.fail("setup: fusermount3 must be setuid root and anuvad installed: %q", out)
		return
	}
	t.pass("installed: %s, and fusermount3 setuid root", strings.TrimSpace(strings.Split(out, "\n")[1]))
	t.session(v)
	if len(t.failed) > 0 {
		return
	}
	user := func(cmd string) string {
		// From /, which the user may enter (root's own folder it may not).
		out, _ := v.sh(fmt.Sprintf("cd / && runuser -u kalpa -- env %s HOME=/home/kalpa sh -c %s 2>&1", t.env, shellQuote(cmd)), 5*time.Minute)
		return strings.TrimSpace(out)
	}

	// Into Downloads, through the network, as a browser would leave them.
	user("mkdir -p ~/Downloads")
	for _, n := range names {
		fi, _ := os.Stat(dmgs[n])
		got := user(fmt.Sprintf(`python3 -c "import urllib.request as u; u.urlretrieve('http://10.0.2.2:%d/%s', '/home/kalpa/Downloads/%s')" && stat -c %%s ~/Downloads/%s`, port, n, n, n))
		if got != strconv.FormatInt(fi.Size(), 10) {
			t.fail("download %s: %q, want %d bytes", n, got, fi.Size())
			return
		}
	}
	t.pass("downloaded into ~/Downloads: %s", strings.Join(names, ", "))

	// The first image opens from Files: the folder's only entry, selected,
	// then Return. The others wait outside Downloads meanwhile.
	user("mkdir -p ~/.later && cd ~/Downloads && for f in *.dmg; do [ \"$f\" = " + shellQuote(names[0]) + " ] || mv \"$f\" ~/.later/; done")
	t.launch(v, "files", "kalpa-files /home/kalpa/Downloads")
	if _, ok := t.waitWindow(v, "org.kalpa.files", "", 2*time.Minute); !ok {
		t.fail("Files didn't open ~/Downloads")
		return
	}
	time.Sleep(2 * time.Second)
	t.screendump("anuvad-1-downloads.png")
	t.key("down", "ret")
	var dir string
	for i := 0; i < 60 && dir == ""; i++ {
		dir = user(`for d in "$XDG_RUNTIME_DIR"/anuvad/*/; do mountpoint -q "$d" && echo "${d%/}"; done | head -n1`)
		if dir == "" {
			time.Sleep(time.Second)
		}
	}
	if dir == "" {
		log := user("tail -n 5 /tmp/files.log; ls -la \"$XDG_RUNTIME_DIR\"/anuvad 2>&1; cat \"$XDG_RUNTIME_DIR\"/anuvad/.*.log 2>&1 | tail -n 5")
		t.fail("opening %s in Files mounted nothing:\n%s", names[0], log)
		return
	}
	time.Sleep(4 * time.Second)
	n := 0
	for _, w := range t.dump(v).windows {
		if anyFold(w.appID, "org.kalpa.files") {
			n++
		}
	}
	shot := t.screendump("anuvad-2-opened.png")
	if n < 2 {
		t.fail("%s mounted at %s, but Files didn't show it in a new window (%d Files windows)", names[0], dir, n)
	} else {
		t.pass("Files opened %s: mounted at %s and shown in a new window (%s)", names[0], dir, filepath.Base(shot))
	}
	user("anuvad eject " + shellQuote(dir))
	user("mv ~/.later/*.dmg ~/Downloads/ 2>/dev/null; rmdir ~/.later")

	mod := user("grep -w fuse /proc/modules | cut -d' ' -f1")
	if mod != "fuse" {
		t.fail("the fuse module isn't loaded: %q", mod)
	} else {
		t.pass("the kernel loaded its fuse module when Anuvad first opened /dev/fuse")
	}

	for _, n := range names {
		img := "/home/kalpa/Downloads/" + n
		dir := user("anuvad open " + shellQuote(img))
		if !strings.HasPrefix(dir, "/run/user/") {
			t.fail("anuvad open %s: %s", n, dir)
			continue
		}
		q := shellQuote(dir)
		opts := user(`awk -v d=` + q + ` '{ gsub(/\\040/, " ", $5) } $5 == d { print $6; for (i = 7; $i != "-"; i++); print $(i+1), $(i+2) }' /proc/self/mountinfo`)
		// Every file through the mount, against Anuvad reading the image itself.
		cmp := user(`cd ` + q + ` && find . -type f | head -n 400 | { n=0; bad=0; while IFS= read -r f; do n=$((n+1)); a=$(sha256sum "$f" 2>/dev/null | cut -c1-64); b=$(anuvad cat ` + shellQuote(img) + ` "${f#.}" 2>/dev/null | sha256sum | cut -c1-64); [ "$a" = "$b" ] || bad=$((bad+1)); done; echo "$n $bad"; }`)
		owner := user("stat -c '%U' " + q + "/*.app 2>/dev/null | sort -u | tr '\\n' ' '")
		write := user("touch " + q + "/new 2>&1 | sed 's/.*: //'")
		listing := user("ls -1 " + q + " | tr '\\n' '|'")
		ej := user("anuvad eject " + q + " && { mountpoint -q " + q + " && echo still-mounted; [ -e " + q + " ] && echo folder-left; true; }")
		f := strings.Fields(cmp)
		ok := len(f) == 2 && f[1] == "0" && f[0] != "0" && strings.Contains(opts, "ro,") && strings.Contains(opts, "fuse.anuvad") &&
			strings.Contains(opts, "nosuid") && strings.Contains(opts, "nodev") && strings.TrimSpace(owner) == "kalpa" &&
			strings.Contains(write, "Read-only file system") && ej == ""
		msg := fmt.Sprintf("%s at %s: %s; %s files read through the mount match the image (%s differ); owner %s; writing: %s; eject %q",
			n, dir, listing, field(f, 0), field(f, 1), strings.TrimSpace(owner), write, ej)
		if ok {
			t.pass("%s; mount %s", msg, strings.ReplaceAll(opts, "\n", " "))
		} else {
			t.fail("%s; mount %q", msg, opts)
		}
	}

	out = user("anuvad open /etc/os-release")
	if !strings.Contains(out, "not a Mac disk image") {
		t.fail("opening a file that isn't a disk image: %q", out)
	} else {
		t.pass("a file that isn't a disk image is refused: %q", out)
	}
	left := user(`ls -A "$XDG_RUNTIME_DIR"/anuvad | tr '\n' ' '`)
	if strings.TrimSpace(left) != "" {
		t.fail("left behind in $XDG_RUNTIME_DIR/anuvad: %s", left)
	}
}

func field(f []string, i int) string {
	if i < len(f) {
		return f[i]
	}
	return "?"
}
