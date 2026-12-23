package main

// kalpa passkeytest: Kalpa Browser's passkeys (ADR-0028) on Kalpa, end to
// end, in QEMU, as a person would use them. The test image's kalpa user gets
// a password; a test site on http://localhost (passkeytest.html, served by
// Python's http.server) makes a passkey, signs in with it and checks what
// the browser gave it with its own CBOR reader and WebCrypto, then has a
// request declined and one aborted. The browser's sheets are answered by
// typing on QEMU's keyboard (a wrong password once, then the right one), and
// the site's verdict is its title, which the compositor's window list shows.

import (
	_ "embed"
	"encoding/base64"
	"errors"
	"flag"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"
	"time"

	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/compose"
	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/image"
)

//go:embed passkeytest.html
var passkeySite []byte

// The kalpa user's password in the test (test images have none).
const passkeyUserPassword = "kalpa"

func cmdPasskeyTest(args []string, stdout, stderr io.Writer) error {
	fs := flag.NewFlagSet("passkeytest", flag.ContinueOnError)
	password := fs.String("password", "kalpa", "root password for the test image")
	noCompose := fs.Bool("no-compose", false, "use the image composed by the last run")
	pos, err := parse(fs, args)
	if err != nil {
		return err
	}
	if len(pos) != 1 {
		return errors.New("usage: kalpa passkeytest [--no-compose] aarch64|pc")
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
		return errors.New("on a Mac, the passkey test runs the aarch64 image")
	}
	work := filepath.Join(outDir(root), "work", "passkeytest-"+im.Name)
	if native {
		work = filepath.Join(root, "out", "work", "passkeytest-"+im.Name)
	}
	serial := map[string]string{"x86_64": "ttyS0", "aarch64": "ttyAMA0"}[im.Arch]
	g := &gate{tag: "passkeytest", root: root, im: im, arg: pos[0], password: *password, out: stdout,
		// A browser and a small web server: less memory than gate 4's VM.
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
	start := time.Now()
	err = t.passkeys(!*noCompose)
	if err == nil && len(t.failed) > 0 {
		err = fmt.Errorf("%d checks failed", len(t.failed))
	}
	g.logf("\n==== passkeys on %s: %s in %s", im.Name, map[bool]string{true: "PASS", false: "FAIL"}[err == nil], time.Since(start).Round(time.Second))
	for _, r := range g.results {
		g.logf("  %s", r)
	}
	g.logf("  files in %s", g.work)
	return err
}

func (t *gate4) passkeys(compose bool) error {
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
	// Room for the partitions the first boot makes (/var), as gate 4 gives.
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
	t.passkeyChecks(v)
	io.WriteString(v.in, "poweroff\n")
	return v.waitExit(5 * time.Minute)
}

func (t *gate4) pass(format string, a ...any) {
	r := "PASS  " + fmt.Sprintf(format, a...)
	t.results = append(t.results, r)
	t.logf("[%s] %s", t.tag, r)
}

func (t *gate4) passkeyChecks(v *vm) {
	// What the browser needs: unix_chkpwd setuid (linux-pam), the browser's
	// PAM service (kalpa-base), and the user's password.
	hash, err := compose.HashPassword(passkeyUserPassword, t.im.Name)
	if err != nil {
		t.fail("password hash: %v", err)
		return
	}
	out, _ := v.sh(`sed -i 's|^kalpa:[^:]*:|kalpa:`+hash+`:|' /etc/shadow; stat -c '%a %U' /usr/sbin/unix_chkpwd; test -f /usr/lib/pam.d/kalpa-browser && echo service`, time.Minute)
	if !strings.Contains(out, "4755 root") || !strings.Contains(out, "service") {
		t.fail("setup: unix_chkpwd must be setuid root and /usr/lib/pam.d/kalpa-browser there: %q", out)
		return
	}
	t.session(v)
	if len(t.failed) > 0 {
		return
	}

	// The site, on this computer's own address (a secure context).
	enc := base64.StdEncoding.EncodeToString(passkeySite)
	v.sh("rm -rf /tmp/pk && mkdir -p /tmp/pk", time.Minute)
	for len(enc) > 0 {
		n := min(len(enc), 2000)
		v.sh("printf %s "+enc[:n]+" >> /tmp/pk/site.b64", time.Minute)
		enc = enc[n:]
	}
	v.sh("base64 -d /tmp/pk/site.b64 > /tmp/pk/index.html && chown -R kalpa:kalpa /tmp/pk", time.Minute)
	v.sh("{ runuser -u kalpa -- setsid python3 -m http.server 8765 --bind 127.0.0.1 --directory /tmp/pk >/tmp/pk/server.log 2>&1 </dev/null & }", time.Minute)
	served := false
	for i := 0; i < 60 && !served; i++ {
		out, _ := v.sh(`python3 -c "import urllib.request as u; print(len(u.urlopen('http://127.0.0.1:8765/').read()))" 2>/dev/null`, time.Minute)
		served = strings.TrimSpace(out) == strconv.Itoa(len(passkeySite))
		if !served {
			time.Sleep(time.Second)
		}
	}
	if !served {
		t.fail("the test site isn't served on http://localhost:8765")
		return
	}

	t.launch(v, "browser", "kalpa-browser http://localhost:8765/")
	const app = "org.kalpa.browser"
	// sheet waits for the browser's nth passkey sheet (it logs each one).
	sheet := func(n int, what string) bool {
		for i := 0; i < 90; i++ {
			out, _ := v.sh("grep -c 'passkey sheet' /tmp/browser.log", time.Minute)
			if c, _ := strconv.Atoi(strings.TrimSpace(out)); c >= n {
				return true
			}
			time.Sleep(time.Second)
		}
		log, _ := v.sh("tail -n 20 /tmp/browser.log", time.Minute)
		t.fail("no passkey sheet to %s:\n%s", what, log)
		return false
	}
	typed := func(s string) {
		keys := strings.Split(s, "")
		t.key(append(keys, "ret")...)
	}

	if _, ok := t.waitWindow(v, app, "waiting: create", 3*time.Minute); !ok {
		t.fail("the site never asked for a passkey (window title %q)", t.browserTitle(v))
		return
	}
	if !sheet(1, "save the passkey") {
		return
	}
	t.screendump("passkey-1-save.png")
	typed(passkeyUserPassword)

	if _, ok := t.waitWindow(v, app, "waiting: get", 2*time.Minute); !ok {
		t.fail("making the passkey didn't finish (window title %q)", t.browserTitle(v))
		return
	}
	if !sheet(2, "sign in") {
		return
	}
	t.screendump("passkey-2-sign-in.png")
	typed("wrong")
	// pam_unix pauses after a wrong password; the sheet comes back.
	if !sheet(3, "ask for the password again") {
		return
	}
	t.screendump("passkey-3-wrong-password.png")
	typed(passkeyUserPassword)

	if _, ok := t.waitWindow(v, app, "waiting: decline", 2*time.Minute); !ok {
		t.fail("signing in didn't finish (window title %q)", t.browserTitle(v))
		return
	}
	if !sheet(4, "decline") {
		return
	}
	t.key("esc")

	w, ok := t.waitWindow(v, app, "PASS", 2*time.Minute)
	if !ok {
		t.fail("the site's verdict: %s", t.browserTitle(v))
		return
	}
	t.pass("the site made a passkey, signed in with it, and checked the signature: %s", strings.TrimPrefix(w.title, "PASS "))
	t.screendump("passkey-4-done.png")
	out, _ = v.sh("stat -c '%a %U' /home/kalpa/.local/share/kalpa-browser/passkeys.json", time.Minute)
	if strings.TrimSpace(out) != "600 kalpa" {
		t.fail("passkeys.json should be the user's alone (600): %q", out)
	} else {
		t.pass("the passkey is kept where only the user can read it (600)")
	}
}

func (t *gate4) browserTitle(v *vm) string {
	for _, w := range t.dump(v).windows {
		if anyFold(w.appID, "org.kalpa.browser") {
			return w.title
		}
	}
	return "(no browser window)"
}
