package main

import (
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"flag"
	"fmt"
	"io"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"runtime"
	"sort"
	"strings"
	"time"

	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/image"
)

// cmdAnuvadRun: Mac programs on Kalpa itself (ANUVAD.md A1, ADR-A003).
// DIR holds programs built on a Mac and, for each, NAME.out: what it printed
// there. NAME.err holds its standard error, NAME.args its arguments (one per
// line) and NAME.in its standard input, when it has them. Each program goes
// into the VM through the network and runs as ./NAME (binfmt_misc hands it to
// anuvad-dyld, as it would for a person), with the environment it ran with on
// the Mac (runEnv), and its output must match the Mac's byte for byte. A
// program whose output differs from a Mac's in known, reviewed ways has that
// diff in NAME.known ("diff NAME.out what-it-printed"); it passes when the
// diff is exactly that.
func cmdAnuvadRun(args []string, stdout, stderr io.Writer) error {
	fs := flag.NewFlagSet("anuvadrun", flag.ContinueOnError)
	password := fs.String("password", "kalpa", "root password for the test image")
	noCompose := fs.Bool("no-compose", false, "use the image composed by the last run")
	pos, err := parse(fs, args)
	if err != nil {
		return err
	}
	if len(pos) != 2 {
		return errors.New("usage: kalpa anuvadrun [--no-compose] aarch64|pc DIR")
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
		return errors.New("on a Mac, the Anuvad test runs the aarch64 image; run the pc one in the build container (kalpa shell kalpa anuvadrun pc DIR)")
	}
	dir := pos[1]
	ents, err := os.ReadDir(dir)
	if err != nil {
		return err
	}
	var progs []string
	files := map[string]string{}
	for _, e := range ents {
		n := e.Name()
		if e.IsDir() || strings.HasPrefix(n, ".") {
			continue
		}
		if strings.ContainsAny(n, "'/\\ ") {
			return fmt.Errorf("%s: name it without spaces or quotes", n)
		}
		files[n] = filepath.Join(dir, n)
		if _, err := os.Stat(filepath.Join(dir, n+".out")); err == nil {
			progs = append(progs, n)
		}
	}
	sort.Strings(progs)
	if len(progs) == 0 {
		return fmt.Errorf("%s: no programs (each needs NAME.out, what it printed on a Mac)", dir)
	}

	work := filepath.Join(outDir(root), "work", "anuvadrun-"+im.Name)
	if native {
		work = filepath.Join(root, "out", "work", "anuvadrun-"+im.Name)
	}
	serial := map[string]string{"x86_64": "ttyS0", "aarch64": "ttyAMA0"}[im.Arch]
	g := &gate{tag: "anuvadrun", root: root, im: im, arg: pos[0], password: *password, out: stdout,
		work: work, native: native, mem: "3072", cmdline: "console=" + serial + ",,115200"}
	g.disk = filepath.Join(g.work, "disk.raw")
	os.RemoveAll(g.work)
	if err := os.MkdirAll(g.work, 0o755); err != nil {
		return err
	}

	// The programs, served on this computer's loopback (10.0.2.2 in the VM).
	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		return err
	}
	srv := &http.Server{Handler: http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		p, ok := files[strings.TrimPrefix(r.URL.Path, "/")]
		if !ok {
			http.NotFound(w, r)
			return
		}
		http.ServeFile(w, r, p)
	})}
	go srv.Serve(ln)
	defer srv.Close()
	port := ln.Addr().(*net.TCPAddr).Port

	t := &gate4{gate: g}
	start := time.Now()
	err = t.anuvadRun(!*noCompose, port, dir, progs)
	if err == nil && len(t.failed) > 0 {
		err = fmt.Errorf("%d checks failed", len(t.failed))
	}
	g.logf("\n==== Mac programs on %s: %s in %s", im.Name, map[bool]string{true: "PASS", false: "FAIL"}[err == nil], time.Since(start).Round(time.Second))
	for _, r := range g.results {
		g.logf("  %s", r)
	}
	g.logf("  files in %s", g.work)
	return err
}

// anuvadPackages are what a Mac program needs on Kalpa so far (A1).
const anuvadPackages = "anuvad,anuvad-dyld,anuvad-libsystem,anuvad-cxx,anuvad-libobjc,anuvad-swift"

// runEnv is the environment the reference runs had on the Mac
// (tools/check.sh): no time zone, so UTC, and the C locale in UTF-8.
const runEnv = "TZ= LANG=C.UTF-8 LC_ALL="

func (g *gate4) anuvadRun(compose bool, port int, dir string, progs []string) error {
	if compose {
		// Python fetches the programs; the rest is Anuvad.
		add := "kalpa-test-firstboot,python," + anuvadPackages
		if g.im.Arch == "aarch64" {
			// The desktop image the other Anuvad and gate tests use, so the
			// image a person opens afterwards with kalpa qemu is still the
			// whole desktop. The pc image stays the console system: its
			// desktop isn't built for x86_64.
			add = "@desktop,kalpa-test-autologin,grim," + add
		}
		if err := g.kalpa("compose", g.arg, "--root-password", g.password, "--add", add); err != nil {
			return fmt.Errorf("compose: %w", err)
		}
	}
	rel := filepath.Join("images", g.im.Name, g.im.Name+".raw")
	if g.native {
		if err := exportTo(g.root, rel, g.disk); err != nil {
			return err
		}
	} else if err := copySparse(filepath.Join(outDir(g.root), rel), g.disk); err != nil {
		return err
	}
	// Room for what first boot makes: slot B and the data partition. As in
	// gate4 and passkeytest; the file is sparse.
	fi, err := os.Stat(g.disk)
	if err != nil {
		return err
	}
	if err := os.Truncate(g.disk, fi.Size()+16<<30); err != nil {
		return err
	}
	v, err := g.boot()
	if err != nil {
		return err
	}
	if _, err := v.login(); err != nil {
		return err
	}
	g.anuvadRunChecks(v, port, dir, progs)
	io.WriteString(v.in, "poweroff\n")
	return v.waitExit(5 * time.Minute)
}

func (g *gate4) anuvadRunChecks(v *vm, port int, dir string, progs []string) {
	out, _ := v.sh("ls -l /usr/lib/anuvad/dyld /usr/lib/anuvad/root/usr/lib/libSystem.B.dylib /usr/lib/binfmt.d/anuvad.conf | wc -l", time.Minute)
	if out != "3" {
		g.fail("setup: anuvad-dyld and anuvad-libsystem must be installed: %q", out)
		return
	}
	// ./program needs the registration; without it, run each through
	// anuvad run so the loader and libSystem are still checked.
	launch := "./"
	out, _ = v.sh("cat /proc/sys/fs/binfmt_misc/anuvad-macho", time.Minute)
	if strings.Contains(out, "enabled") && strings.Contains(out, "interpreter /usr/lib/anuvad/dyld") {
		g.pass("anuvad-dyld installed and registered for Mach-O programs (binfmt_misc)")
	} else {
		why, _ := v.sh("ls /proc/sys/fs/binfmt_misc 2>&1 | head -5; systemctl status systemd-binfmt --no-pager 2>&1 | head -8", time.Minute)
		g.fail("binfmt_misc: Mach-O programs aren't registered, so ./program can't run; using anuvad run instead:\n%s", why)
		launch = "anuvad run ./"
	}

	fetch := func(n string) string {
		return fmt.Sprintf(`python3 -c "import urllib.request as u; u.urlretrieve('http://10.0.2.2:%d/%s', '/root/mac/%s')"`, port, n, n)
	}
	v.sh("mkdir -p /root/mac", time.Minute)
	for _, p := range progs {
		var get []string
		for _, n := range []string{p, p + ".out", p + ".err", p + ".args", p + ".in", p + ".known"} {
			if _, err := os.Stat(filepath.Join(dir, n)); err == nil {
				get = append(get, fetch(n))
			}
		}
		if out, err := v.sh(strings.Join(get, " && ")+" && chmod +x /root/mac/"+p+" && echo fetched", 5*time.Minute); err != nil || !strings.HasSuffix(out, "fetched") {
			g.fail("%s: download: %q %v", p, out, err)
			continue
		}
		var args []string
		if b, err := os.ReadFile(filepath.Join(dir, p+".args")); err == nil {
			for _, a := range strings.Split(strings.TrimRight(string(b), "\n"), "\n") {
				args = append(args, shellQuote(a))
			}
		}
		in := "/dev/null"
		if _, err := os.Stat(filepath.Join(dir, p+".in")); err == nil {
			in = p + ".in"
		}
		run := fmt.Sprintf("cd /root/mac && env %s %s%s %s < %s > %s.got 2> %s.goterr; echo \"exit $?\"", runEnv, launch, p, strings.Join(args, " "), in, p, p)
		out, err := v.sh(run, 5*time.Minute)
		if err != nil || !strings.HasSuffix(out, "exit 0") {
			msg, _ := v.sh(fmt.Sprintf("head -c 2000 /root/mac/%s.goterr", p), time.Minute)
			g.fail("%s: %q %v\n%s", p, out, err, msg)
			continue
		}
		want, _ := os.ReadFile(filepath.Join(dir, p+".out"))
		sum := sha256.Sum256(want)
		got, _ := v.sh(fmt.Sprintf("sha256sum < /root/mac/%s.got | cut -d' ' -f1", p), time.Minute)
		same := "output identical to the Mac's"
		if got != hex.EncodeToString(sum[:]) {
			known, err := os.ReadFile(filepath.Join(dir, p+".known"))
			if err == nil {
				d, _ := v.sh(fmt.Sprintf("cd /root/mac && diff %s.out %s.got > %s.diff; cmp %s.diff %s.known && echo same", p, p, p, p, p), time.Minute)
				if strings.HasSuffix(d, "same") {
					n := 0
					for _, l := range strings.Split(string(known), "\n") {
						if strings.HasPrefix(l, "<") {
							n++
						}
					}
					same = fmt.Sprintf("output the Mac's apart from %d reviewed lines", n)
				}
			}
			if same == "output identical to the Mac's" {
				diff, _ := v.sh(fmt.Sprintf("cd /root/mac && diff %s.out %s.got | head -20", p, p), time.Minute)
				g.fail("%s: its output differs from the Mac's:\n%s", p, diff)
				continue
			}
		}
		errOK := "nothing on standard error"
		if _, err := os.Stat(filepath.Join(dir, p+".err")); err == nil {
			d, _ := v.sh(fmt.Sprintf("cd /root/mac && cmp %s.err %s.goterr && echo same", p, p), time.Minute)
			if !strings.HasSuffix(d, "same") {
				g.fail("%s: its standard error differs from the Mac's: %q", p, d)
				continue
			}
			errOK = "standard error identical too"
		} else if e, _ := v.sh(fmt.Sprintf("wc -c < /root/mac/%s.goterr", p), time.Minute); e != "0" {
			g.fail("%s: unexpected standard error: %s bytes", p, e)
			continue
		}
		lines := strings.Count(string(want), "\n")
		g.pass("%s%s: %s (%d lines), %s", launch, p, same, lines, errOK)
	}

	// By name through the tool too.
	if len(progs) > 0 && launch == "./" {
		out, _ := v.sh(fmt.Sprintf("cd /root/mac && anuvad run ./%s > run.got 2>&1; echo \"exit $?\"; cmp run.got %s.out && echo same", progs[0], progs[0]), time.Minute)
		if strings.Contains(out, "exit 0") && strings.HasSuffix(out, "same") {
			g.pass("anuvad run ./%s: the same output", progs[0])
		} else {
			g.fail("anuvad run ./%s: %q", progs[0], out)
		}
	}
}
