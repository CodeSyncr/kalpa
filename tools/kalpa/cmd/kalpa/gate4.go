package main

import (
	"bytes"
	"encoding/base64"
	"errors"
	"flag"
	"fmt"
	"image/png"
	"io"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"runtime"
	"sort"
	"strconv"
	"strings"
	"time"

	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/image"
)

// Gate 4 (ADR-0020): the desktop session in QEMU, at 150%. On a Mac it runs
// QEMU on the Mac's own CPU; the guest's virtio-gpu has no 3D, so the
// compositor and pages render on the CPU.
//
//  1. the session: kalpa-compositor started by kalpa-session on virtio-gpu's KMS;
//     grim's capture of the screen (wlr-screencopy) matches QEMU's screendump
//  2. Kalpa Browser, gtk4-demo, a Qt 6 app and xterm (through Xwayland) each
//     map a window whose buffer is at least 1.5x its size (crisp at 150%)
//  3. window management (snap, maximise, minimise, spaces) by keyboard,
//     with the frame-time log recorded as a histogram; an X11 app going full
//     screen covers the whole output, menu bar and dock included
//  4. a second monitor connected and disconnected; the session survives and
//     no window is left off screen
//  5. every device suspended and resumed (pm_test=devices); the session draws again
func cmdGate4(args []string, stdout, stderr io.Writer) error {
	fs := flag.NewFlagSet("gate4", flag.ContinueOnError)
	password := fs.String("password", "kalpa", "root password for the test image")
	noCompose := fs.Bool("no-compose", false, "use the image composed by the last run")
	pos, err := parse(fs, args)
	if err != nil {
		return err
	}
	if len(pos) != 1 {
		return errors.New("usage: kalpa gate4 [--no-compose] aarch64|pc")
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
		return errors.New("on a Mac, gate 4 runs the aarch64 image (the pc image needs a Linux host)")
	}
	work := filepath.Join(outDir(root), "work", "gate4-"+im.Name)
	if native {
		// The build container's out/ is a Docker volume; the run's files
		// live on the Mac.
		work = filepath.Join(root, "out", "work", "gate4-"+im.Name)
	}
	serial := map[string]string{"x86_64": "ttyS0", "aarch64": "ttyAMA0"}[im.Arch]
	g := &gate{tag: "gate4", root: root, im: im, arg: pos[0], password: *password, out: stdout,
		work: work, native: native, mem: "4096",
		cmdline: "console=" + serial + ",,115200 systemd.setenv=KALPA_SCALE=1.5 systemd.setenv=KALPA_FRAME_LOG=" + frameLog}
	g.disk = filepath.Join(g.work, "disk.raw")
	os.RemoveAll(g.work)
	if err := os.MkdirAll(g.work, 0o755); err != nil {
		return err
	}
	t := &gate4{gate: g, mon: filepath.Join(g.work, "monitor.sock")}
	g.qemuExtra = []string{
		// Two heads: the second starts disconnected, for the hotplug check.
		"-device", "virtio-gpu-pci,xres=1920,yres=1200,max_outputs=2",
		"-device", "qemu-xhci", "-device", "usb-kbd", "-device", "usb-tablet",
		"-monitor", "unix:" + t.mon + ",server=on,wait=off",
	}
	start := time.Now()
	err = t.run(!*noCompose)
	g.logf("\n==== gate 4 on %s: %s in %s", im.Name, map[bool]string{true: "PASS", false: "FAIL"}[err == nil], time.Since(start).Round(time.Second))
	for _, r := range g.results {
		g.logf("  %s", r)
	}
	for _, r := range openGate4 {
		g.logf("  OPEN  %s", r)
	}
	g.logf("  files in %s", g.work)
	return err
}

const frameLog = "/tmp/kalpa-frames.log"

// Kalpa ships no procps (pgrep, pkill), so the gate reads /proc itself.
const (
	// compositorPID prints the pid of kalpa's compositor: the oldest, so a
	// nested one started later doesn't count.
	compositorPID = `for p in /proc/[0-9]*; do [ "$(cat $p/comm 2>/dev/null)" = kalpa-composito ] && [ "$(stat -c %U $p 2>/dev/null)" = kalpa ] && echo ${p#/proc/}; done | sort -n | head -n1`
	// kalpaProcs prints the names of kalpa's processes, one per line.
	kalpaProcs = `for p in /proc/[0-9]*; do [ "$(stat -c %U $p 2>/dev/null)" = kalpa ] && cat $p/comm 2>/dev/null; done`
)

// killMatching is a shell command that kills every process whose command
// line contains pat (which must not contain a single quote).
func killMatching(pat string) string {
	return `for p in /proc/[0-9]*; do case "$(tr '\0' ' ' < $p/cmdline 2>/dev/null)" in *'` + pat + `'*) kill ${p#/proc/};; esac; done`
}

// The rows that need the test PC and the Pi 5 (ADR-0020).
var openGate4 = []string{
	"real DRM on the test PC and the Pi 5 (v3d), at the panels' own refresh rates",
	"the frame-time pass mark (0 dropped at 60 Hz on the PC, < 1% on the Pi 5): QEMU renders on an emulated GPU",
	"input-to-photon latency (camera or LDAT-style rig)",
	"hotplug with real cables; S3 suspend on the test PC; the Pi 5's suspend",
}

type gate4 struct {
	*gate
	mon    string
	env    string // the session's environment, for apps started as kalpa
	failed []string
	pid    string // the compositor's process id
}

func (t *gate4) fail(format string, a ...any) {
	r := "FAIL  " + fmt.Sprintf(format, a...)
	t.failed = append(t.failed, r)
	t.results = append(t.results, r)
	t.logf("[%s] %s", t.tag, r)
}

// monitor sends commands to QEMU's monitor, a moment apart.
func (t *gate4) monitor(cmds ...string) error {
	c, err := net.Dial("unix", t.mon)
	if err != nil {
		return err
	}
	defer c.Close()
	for _, cmd := range cmds {
		fmt.Fprintf(c, "%s\n", cmd)
		time.Sleep(400 * time.Millisecond)
	}
	return nil
}

func (t *gate4) key(keys ...string) {
	var cmds []string
	for _, k := range keys {
		cmds = append(cmds, "sendkey "+k)
	}
	if err := t.monitor(cmds...); err != nil {
		t.logf("[gate4] monitor: %v", err)
	}
	time.Sleep(time.Second)
}

func (t *gate4) screendump(name string) string {
	path := filepath.Join(t.work, name)
	os.Remove(path)
	if err := t.monitor("screendump " + path + " -f png"); err != nil {
		return ""
	}
	for i := 0; i < 20; i++ {
		if fi, err := os.Stat(path); err == nil && fi.Size() > 0 {
			time.Sleep(300 * time.Millisecond)
			return path
		}
		time.Sleep(250 * time.Millisecond)
	}
	return ""
}

func (t *gate4) run(compose bool) error {
	if compose {
		if err := t.kalpa("compose", t.arg, "--root-password", t.password,
			"--add", "@desktop,kalpa-test-autologin,kalpa-test-firstboot,xterm,gtk4,qt6-hello,grim"); err != nil {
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
	for _, check := range []func(*vm){t.session, t.capture, t.apps, t.windows, t.fullscreen, t.hotplug, t.suspend} {
		if err := v.alive(); err != nil {
			return err
		}
		check(v)
	}
	t.histogram(v)
	io.WriteString(v.in, "poweroff\n")
	if err := v.waitExit(5 * time.Minute); err != nil {
		return err
	}
	if len(t.failed) > 0 {
		return fmt.Errorf("%d checks failed", len(t.failed))
	}
	return nil
}

func copySparse(src, dst string) error {
	if err := exec.Command("cp", "--sparse=always", src, dst).Run(); err != nil {
		return fmt.Errorf("copy %s: %w (compose it first)", src, err)
	}
	return nil
}

// session: the compositor runs as kalpa, on the GPU's KMS, at 150%.
func (t *gate4) session(v *vm) {
	var out string
	for i := 0; i < 60; i++ {
		out, _ = v.sh(`KU=$(id -u kalpa); ls /run/user/$KU 2>/dev/null | grep -E '^wayland-[0-9]+$' | head -n1; ls /tmp/.X11-unix 2>/dev/null | head -n1; `+compositorPID+`; echo $KU`, time.Minute)
		if f := strings.Fields(out); len(f) == 4 {
			break
		}
		time.Sleep(2 * time.Second)
	}
	f := strings.Fields(out)
	if len(f) != 4 {
		log, _ := v.sh("journalctl -b -u kalpa-autologin --no-pager -o cat | tail -n 10; journalctl -b -t kalpa-session --no-pager -o cat | tail -n 25", time.Minute)
		t.fail("session: no compositor with a Wayland and an X11 socket after 2 minutes (%q):\n%s", out, log)
		return
	}
	t.pid = f[2]
	t.env = fmt.Sprintf("XDG_RUNTIME_DIR=/run/user/%s WAYLAND_DISPLAY=%s DISPLAY=:%s", f[3], f[0], strings.TrimPrefix(f[1], "X"))
	time.Sleep(5 * time.Second) // the shell's first frame
	info, _ := v.sh(`cat /proc/`+t.pid+`/environ | tr '\0' '\n' | grep -E '^KALPA_(SCALE|FRAME_LOG)='; ls -l /proc/`+t.pid+`/fd 2>/dev/null | grep -o '/dev/dri/card[0-9]*' | sort -u; `+kalpaProcs+` | grep -E 'kalpa-shell|Xwayland' | sort -u | tr '\n' ' '`, time.Minute)
	dump := t.dump(v)
	if !strings.Contains(info, "/dev/dri/card") || !strings.Contains(info, "kalpa-shell") || !strings.Contains(info, "Xwayland") {
		t.fail("session: compositor %s, but: %s", t.pid, strings.ReplaceAll(info, "\n", "; "))
		return
	}
	if !strings.Contains(dump.scaleLine, "scale 1.5") {
		t.fail("session: the output is not at 150%%: %q", dump.scaleLine)
		return
	}
	shot := t.screendump("01-desktop.png")
	t.pass("session: kalpa-compositor (pid %s) on %s from kalpa-session, with kalpa-shell and Xwayland; %s (%s)",
		t.pid, regexp.MustCompile(`/dev/dri/card\d+`).FindString(info), strings.Join(dump.outputs, "; "), filepath.Base(shot))
}

// capture: grim copies the top-left corner of the screen through
// wlr-screencopy; the copy is right side up and matches QEMU's screendump of
// the same pixels.
func (t *gate4) capture(v *vm) {
	if t.env == "" {
		return
	}
	diff, flipped, err := t.onScreen(v, "02-capture-grim.png", "02-capture-qemu.png")
	if err != nil {
		t.fail("capture: %v", err)
		return
	}
	if diff > 3 || flipped <= diff {
		t.fail("capture: grim's picture differs from the screen by %.1f per channel (%.1f upside down)", diff, flipped)
		return
	}
	t.pass("capture: grim (wlr-screencopy) copied 480x300 pixels of the screen; they match QEMU's screendump to %.2f per channel (02-capture-grim.png)", diff)
}

// onScreen compares what the compositor drew with what the screen shows:
// grim's copy (wlr-screencopy) of the top-left 320x200 logical pixels,
// 480x300 at 150% (the menu bar's left end and the desktop under it: no
// clock, no pointer), against QEMU's screendump. It returns the mean
// difference per channel, upright and upside down.
func (t *gate4) onScreen(v *vm, grimName, qemuName string) (diff, flipped float64, err error) {
	out, _ := v.sh(fmt.Sprintf("runuser -u kalpa -- env %s grim -g '0,0 320x200' /tmp/grim.png 2>&1 && base64 /tmp/grim.png", t.env), 2*time.Minute)
	raw, err := base64.StdEncoding.DecodeString(strings.Join(strings.Fields(out), ""))
	if err != nil {
		return 0, 0, fmt.Errorf("grim: %s", firstLines(out, 5))
	}
	grim, err := png.Decode(bytes.NewReader(raw))
	if err != nil {
		return 0, 0, fmt.Errorf("grim's PNG: %v", err)
	}
	os.WriteFile(filepath.Join(t.work, grimName), raw, 0o644)
	f, err := os.Open(t.screendump(qemuName))
	if err != nil {
		return 0, 0, fmt.Errorf("QEMU screendump: %v", err)
	}
	ref, err := png.Decode(f)
	f.Close()
	if err != nil {
		return 0, 0, fmt.Errorf("QEMU screendump: %v", err)
	}
	if b := grim.Bounds(); b.Dx() != 480 || b.Dy() != 300 {
		return 0, 0, fmt.Errorf("grim's picture is %dx%d, not 480x300", b.Dx(), b.Dy())
	}
	return imageDiff(grim, ref, false), imageDiff(grim, ref, true), nil
}

// launch starts cmd in the session as kalpa.
func (t *gate4) launch(v *vm, name, cmd string) {
	// Braced: v.sh appends "; echo", and "& ;" is a syntax error.
	v.sh(fmt.Sprintf("{ runuser -u kalpa -- env %s setsid sh -c %s >/tmp/%s.log 2>&1 </dev/null & }", t.env, shellQuote(cmd), name), time.Minute)
}

func shellQuote(s string) string { return "'" + strings.ReplaceAll(s, "'", `'\''`) + "'" }

type window struct {
	appID, title   string
	x11            bool
	x, y, w, h     int
	sw, sh, bw, bh int
	ratio          float64
	zone           string
	// Kalpa draws its title bar.
	ssd bool
}

type dumpResult struct {
	scaleLine string
	windows   []window
	outputs   []string
	frames    string
}

var (
	windowRe = regexp.MustCompile(`window app_id="((?:[^"\\]|\\.)*)" title="((?:[^"\\]|\\.)*)" x11=(\w+) at=(-?\d+),(-?\d+) size=(\d+)x(\d+) surface=(\d+)x(\d+) buffer=(\d+)x(\d+) ratio=([\d.]+) zone=(\S+) ssd=(\w+)`)
	outputRe = regexp.MustCompile(`output (\S+) at (-?\d+),(-?\d+) size (\d+)x(\d+) \(logical\)`)
)

// dump asks the compositor to log its windows and outputs (a file in its
// runtime folder, checked every second) and reads them from the journal.
func (t *gate4) dump(v *vm) dumpResult {
	rt := strings.TrimPrefix(strings.Fields(t.env)[0], "XDG_RUNTIME_DIR=")
	v.sh("touch "+rt+"/kalpa-dump-windows; sleep 2", time.Minute)
	// The session's processes live in the login session's scope, not the
	// kalpa-autologin unit, so read them by their tag.
	out, _ := v.sh("journalctl -b -t kalpa-session --no-pager -o cat | tail -n 80", time.Minute)
	lines := strings.Split(out, "\n")
	start := -1
	for i, l := range lines {
		if strings.Contains(l, "windows: ") && strings.Contains(l, " on space ") {
			start = i
		}
	}
	var d dumpResult
	if start < 0 {
		return d
	}
	d.scaleLine = lines[start]
	for _, l := range lines[start+1:] {
		if m := windowRe.FindStringSubmatch(l); m != nil {
			n := func(i int) int { x, _ := strconv.Atoi(m[i]); return x }
			r, _ := strconv.ParseFloat(m[12], 64)
			d.windows = append(d.windows, window{appID: m[1], title: m[2], x11: m[3] == "true", x: n(4), y: n(5), w: n(6), h: n(7),
				sw: n(8), sh: n(9), bw: n(10), bh: n(11), ratio: r, zone: m[13], ssd: m[14] == "true"})
		} else if m := outputRe.FindStringSubmatch(l); m != nil {
			d.outputs = append(d.outputs, fmt.Sprintf("%s %sx%s at %s,%s", m[1], m[4], m[5], m[2], m[3]))
		} else if i := strings.Index(l, "frames: "); i >= 0 {
			d.frames = l[i+len("frames: "):]
			break
		} else if strings.Contains(l, "windows: ") {
			break
		}
	}
	return d
}

// anyFold: is id one of the "|"-separated ids in want (ignoring case)?
func anyFold(id, want string) bool {
	for _, w := range strings.Split(want, "|") {
		if strings.EqualFold(id, w) {
			return true
		}
	}
	return false
}

// waitWindow waits until a window whose app id matches appears (and, if
// title is set, has that title); it returns the last dump.
func (t *gate4) waitWindow(v *vm, appID, title string, d time.Duration) (window, bool) {
	deadline := time.Now().Add(d)
	for {
		for _, w := range t.dump(v).windows {
			if anyFold(w.appID, appID) && (title == "" || strings.Contains(w.title, title)) && w.bw > 0 {
				return w, true
			}
		}
		if time.Now().After(deadline) {
			return window{}, false
		}
		time.Sleep(3 * time.Second)
	}
}

// apps: each app maps a window drawn at the output's resolution.
func (t *gate4) apps(v *vm) {
	if t.env == "" {
		t.fail("apps: no session")
		return
	}
	type app struct {
		name, cmd, appID, title string
		wait                    time.Duration
		// Kalpa draws its title bar (xdg-decoration server-side, or an
		// X11 window); otherwise the app draws its own.
		ssd bool
	}
	apps := []app{
		// example.com proves the page loaded (its title) over the network,
		// TLS included.
		{"Kalpa Browser", "kalpa-browser https://example.com/", "org.kalpa.browser", "Example Domain", 3 * time.Minute, false},
		// Without a session bus GTK names the window after the program.
		// GTK has no xdg-decoration: it always draws its own.
		{"GTK 4 (gtk4-demo)", "gtk4-demo", "org.gtk.Demo4|gtk4-demo", "", 2 * time.Minute, false},
		{"Qt 6 (qt6-hello)", "qt6-hello", "org.kalpa.QtHello", "", 2 * time.Minute, true},
		{"X11 (xterm, Xwayland)", "xterm -geometry 90x28 -fa Monospace -fs 11", "XTerm", "", time.Minute, true},
	}
	for i, a := range apps {
		t.launch(v, strings.Fields(a.cmd)[0], a.cmd)
		w, ok := t.waitWindow(v, a.appID, a.title, a.wait)
		if !ok {
			log, _ := v.sh("tail -n 12 /tmp/"+strings.Fields(a.cmd)[0]+".log", time.Minute)
			why := ""
			if a.title != "" {
				if w2, ok2 := t.waitWindow(v, a.appID, "", time.Second); ok2 {
					why = fmt.Sprintf(" (a window, titled %q)", w2.title)
				}
			}
			t.fail("%s: no window %s%s%s; its log:\n%s", a.name, a.appID, map[bool]string{true: " titled " + strconv.Quote(a.title), false: ""}[a.title != ""], why, log)
			continue
		}
		time.Sleep(3 * time.Second)
		shot := t.screendump(fmt.Sprintf("%02d-%s.png", i+2, strings.ToLower(strings.Fields(a.cmd)[0])))
		kind := "Wayland"
		if w.x11 {
			kind = "X11"
		}
		desc := fmt.Sprintf("%s: %s window %dx%d, buffer %dx%d for a %dx%d surface (%.2fx) (%s)", a.name, kind, w.w, w.h, w.bw, w.bh, w.sw, w.sh, w.ratio, filepath.Base(shot))
		bars := map[bool]string{true: "Kalpa's title bar", false: "its own title bar"}
		switch {
		case w.ratio < 1.49:
			t.fail("%s: not crisp at 150%%", desc)
		case w.ssd != a.ssd:
			t.fail("%s: has %s, want %s", desc, bars[w.ssd], bars[a.ssd])
		default:
			desc += ", " + bars[w.ssd]
			t.pass("%s", desc)
		}
	}
}

// windows: snapping, maximise, minimise and spaces by keyboard, on the
// window with focus (the last one opened).
func (t *gate4) windows(v *vm) {
	if t.env == "" {
		return
	}
	before := t.dump(v)
	if len(before.windows) == 0 {
		t.fail("window management: no windows to manage")
		return
	}
	type step struct {
		keys []string
		want string // the focused window's zone afterwards
	}
	steps := []step{
		{[]string{"meta_l-left"}, "Left"},
		{[]string{"meta_l-right"}, "Right"},
		{[]string{"meta_l-up"}, "TopRight"},
		{[]string{"meta_l-down", "meta_l-down"}, "BottomRight"},
		{[]string{"meta_l-up", "meta_l-up", "meta_l-up"}, "Maximized"},
	}
	var got []string
	focused := ""
	for _, s := range steps {
		t.key(s.keys...)
		d := t.dump(v)
		zone := "?"
		for _, w := range d.windows {
			if focused == "" && w.zone != "None" {
				focused = w.appID
			}
			if w.appID == focused {
				zone = strings.TrimSuffix(strings.TrimPrefix(w.zone, "Some("), ")")
			}
		}
		got = append(got, zone)
		if zone != s.want {
			t.fail("window management: after %s the window is %s, want %s (zones so far: %s)", strings.Join(s.keys, " "), zone, s.want, strings.Join(got, " → "))
			return
		}
	}
	t.screendump("06-maximized.png")
	// Super+Down twice: restore, then minimise.
	t.key("meta_l-down", "meta_l-down")
	dm := t.dump(v)
	for _, w := range dm.windows {
		if w.appID == focused {
			t.fail("window management: %s still shown after Super+Down twice from maximised (zone %s)", focused, w.zone)
			return
		}
	}
	// Super+2 shows space 2 (empty), Super+1 brings space 1 back.
	t.key("meta_l-2")
	d2 := t.dump(v)
	t.screendump("07-space-2.png")
	t.key("meta_l-1")
	d1 := t.dump(v)
	if !strings.Contains(d2.scaleLine, "on space 2") || len(d2.windows) != 0 || !strings.Contains(d1.scaleLine, "on space 1") || len(d1.windows) != len(dm.windows) {
		t.fail("spaces: Super+2 then Super+1 gave %q (%d windows) then %q (%d windows, %d before)", d2.scaleLine, len(d2.windows), d1.scaleLine, len(d1.windows), len(dm.windows))
		return
	}
	t.pass("window management: Super+arrows took %s through %s, then minimised it; Super+2 and Super+1 switched spaces (%d windows, %d after minimising)",
		focused, strings.Join(got, " → "), len(before.windows), len(dm.windows))
}

// fullscreen: xterm asks for full screen (_NET_WM_STATE_FULLSCREEN); its
// window covers the whole output, over the menu bar and the dock.
func (t *gate4) fullscreen(v *vm) {
	if t.env == "" {
		return
	}
	t.launch(v, "xterm-fs", "xterm -fullscreen -T kalpa-fullscreen -fa Monospace -fs 11")
	w, ok := t.waitWindow(v, "XTerm", "kalpa-fullscreen", 2*time.Minute)
	if !ok {
		t.fail("full screen: xterm -fullscreen never showed")
		return
	}
	time.Sleep(2 * time.Second)
	d := t.dump(v)
	for _, x := range d.windows {
		if strings.Contains(x.title, "kalpa-fullscreen") {
			w = x
		}
	}
	shot := t.screendump("07b-fullscreen.png")
	v.sh(killMatching("xterm -fullscreen"), time.Minute)
	if len(d.outputs) == 0 {
		t.fail("full screen: no outputs in the window dump")
		return
	}
	var ow, oh int
	fmt.Sscanf(strings.Fields(d.outputs[0])[1], "%dx%d", &ow, &oh)
	if w.x != 0 || w.y != 0 || w.w != ow || w.h != oh {
		t.fail("full screen: xterm is %dx%d at %d,%d; the output is %dx%d", w.w, w.h, w.x, w.y, ow, oh)
		return
	}
	t.pass("full screen: xterm -fullscreen covers the whole %dx%d output, menu bar and dock included (%s)", ow, oh, filepath.Base(shot))
}

// hotplug: a second head connects and disconnects (as a cable would, through
// the connector's status in sysfs); the session survives and every window
// ends up on the remaining screen.
func (t *gate4) hotplug(v *vm) {
	if t.env == "" {
		return
	}
	conn, _ := v.sh("ls -d /sys/class/drm/card*-Virtual-2 2>/dev/null | head -n1", time.Minute)
	if conn == "" {
		t.fail("hotplug: no second virtio-gpu connector")
		return
	}
	// Forcing the connector reprobes it, but the kernel then leaves the
	// hotplug event to output polling, which virtio-gpu doesn't use. A real
	// cable's interrupt sends the event, so send the same "change" on the
	// card (the connector's parent).
	plug := func(status string) {
		v.sh("echo "+status+" > "+conn+"/status; echo change > "+conn+"/../uevent; sleep 4", time.Minute)
	}
	plug("on")
	two := t.dump(v)
	t.screendump("08-two-screens.png")
	plug("off")
	one := t.dump(v)
	plug("detect")
	pid, _ := v.sh(compositorPID, time.Minute)
	if pid != t.pid {
		t.fail("hotplug: the compositor restarted (pid %s, was %s)", pid, t.pid)
		return
	}
	if len(two.outputs) != 2 || len(one.outputs) != 1 {
		t.fail("hotplug: outputs %v after connecting, %v after disconnecting", two.outputs, one.outputs)
		return
	}
	var ow, oh int
	fmt.Sscanf(strings.Fields(one.outputs[0])[1], "%dx%d", &ow, &oh)
	for _, w := range one.windows {
		if w.x+w.w <= 0 || w.y+w.h <= 0 || w.x >= ow || w.y >= oh {
			t.fail("hotplug: %s is off screen at %d,%d after the second screen went", w.appID, w.x, w.y)
			return
		}
	}
	t.pass("hotplug: %s connected (%s), then disconnected; compositor kept running (pid %s), %d windows on %s",
		filepath.Base(conn), strings.Join(two.outputs, " + "), pid, len(one.windows), one.outputs[0])
}

// suspend: devices suspended and resumed (pm_test); afterwards the compositor
// still runs and presents new frames.
func (t *gate4) suspend(v *vm) {
	if t.env == "" {
		return
	}
	n0, _ := v.sh("wc -l < "+frameLog, time.Minute)
	// QEMU's Arm machine has nothing that can wake a sleeping guest: its
	// only clock is rtc-efi, with no alarm, and the USB keyboard can't wake
	// it from s2idle. pm_test=devices suspends every device (the GPU the
	// compositor draws on included), waits 5 seconds and resumes by itself.
	// Real sleep and wake stay a hardware check (ADR-0020).
	out, err := v.sh("echo devices > /sys/power/pm_test && echo freeze > /sys/power/state; echo rc=$?; echo none > /sys/power/pm_test", 3*time.Minute)
	if err != nil || !strings.Contains(out, "rc=0") {
		t.fail("suspend: pm_test=devices, freeze: %s %v", out, err)
		return
	}
	time.Sleep(3 * time.Second)
	// Something to draw: move the pointer and open Kalpa Bar.
	t.monitor("mouse_move 40 40", "mouse_move -40 -40")
	t.key("alt-spc")
	time.Sleep(2 * time.Second)
	shot := t.screendump("09-after-resume.png")
	t.key("esc")
	time.Sleep(2 * time.Second)
	// Frames drawn are not frames shown: QEMU's virtio-gpu loses its buffers
	// in a suspend, and the screen stays black until the compositor makes
	// new ones.
	diff, flipped, shownErr := t.onScreen(v, "09-after-resume-grim.png", "09-after-resume-qemu.png")
	n1, _ := v.sh("wc -l < "+frameLog, time.Minute)
	pid, _ := v.sh(compositorPID, time.Minute)
	slept, _ := v.sh("journalctl -b -k --no-pager -o cat | grep -E 'PM: suspend (entry|exit)' | tail -n2 | tr '\\n' ' '", time.Minute)
	a, _ := strconv.Atoi(strings.TrimSpace(n0))
	b, _ := strconv.Atoi(strings.TrimSpace(n1))
	switch {
	case pid != t.pid:
		t.fail("suspend: the compositor restarted (pid %s, was %s)", pid, t.pid)
	case b <= a:
		t.fail("suspend: no frames after resume (%d before, %d after)", a, b)
	case shownErr != nil:
		t.fail("suspend: after resume: %v", shownErr)
	case diff > 3 || flipped <= diff:
		t.fail("suspend: the compositor drew %d frames after resume, but the screen doesn't show them: grim and QEMU's screendump differ by %.1f per channel (%s)",
			b-a, diff, filepath.Base(shot))
	default:
		t.pass("suspend: every device suspended and resumed (pm_test=devices, s2idle: %s); compositor kept running (pid %s), drew %d frames after resume, and the screen shows them (grim matches QEMU's screendump to %.2f per channel) (%s)",
			strings.TrimSpace(slept), pid, b-a, diff, filepath.Base(shot))
	}
}

// histogram turns the compositor's frame log into frame-time and
// render-time histograms (recorded; not judged in QEMU, ADR-0020).
func (t *gate4) histogram(v *vm) {
	out, err := v.sh("cat "+frameLog, 2*time.Minute)
	if err != nil || out == "" {
		t.fail("frame timing: no frame log (%v)", err)
		return
	}
	type bucket struct {
		label string
		max   float64 // ms
		n     int
	}
	intervals := []*bucket{{"≤ 17 ms (60 Hz)", 17.5, 0}, {"17–34 ms", 34, 0}, {"34–50 ms", 50, 0}, {"> 50 ms", 1e18, 0}}
	renders := []*bucket{{"< 2 ms", 2, 0}, {"2–4 ms", 4, 0}, {"4–8 ms", 8, 0}, {"8–16 ms", 16, 0}, {"> 16 ms", 1e18, 0}}
	var frames, animated, missed int
	var rs []float64
	for _, l := range strings.Split(out, "\n") {
		f := strings.Fields(l)
		if len(f) != 6 {
			continue
		}
		frames++
		iv, _ := strconv.ParseFloat(f[2], 64)
		rd, _ := strconv.ParseFloat(f[3], 64)
		mi, _ := strconv.Atoi(f[5])
		rs = append(rs, rd/1000)
		for _, b := range renders {
			if rd/1000 < b.max {
				b.n++
				break
			}
		}
		if f[4] == "1" && iv > 0 {
			animated++
			missed += mi
			for _, b := range intervals {
				if iv/1000 <= b.max {
					b.n++
					break
				}
			}
		}
	}
	sort.Float64s(rs)
	pct := func(p float64) float64 {
		if len(rs) == 0 {
			return 0
		}
		return rs[int(p*float64(len(rs)-1))]
	}
	var b strings.Builder
	fmt.Fprintf(&b, "Frames presented: %d (%d while animating), dropped while animating: %d\n\n", frames, animated, missed)
	fmt.Fprintf(&b, "Frame interval while animating:\n")
	bar := func(n, total int) string {
		if total == 0 {
			return ""
		}
		return strings.Repeat("█", (n*40+total-1)/total)
	}
	for _, x := range intervals {
		fmt.Fprintf(&b, "  %-16s %6d  %s\n", x.label, x.n, bar(x.n, animated))
	}
	fmt.Fprintf(&b, "\nRender time per frame (median %.1f ms, 95th percentile %.1f ms, max %.1f ms):\n", pct(0.5), pct(0.95), pct(1))
	for _, x := range renders {
		fmt.Fprintf(&b, "  %-16s %6d  %s\n", x.label, x.n, bar(x.n, frames))
	}
	os.WriteFile(filepath.Join(t.work, "frames.log"), []byte(out+"\n"), 0o644)
	os.WriteFile(filepath.Join(t.work, "frame-histogram.txt"), []byte(b.String()), 0o644)
	t.logf("[gate4] frame timing:\n%s", b.String())
	if frames == 0 {
		t.fail("frame timing: the frame log has no frames")
		return
	}
	t.pass("frame timing: %d frames, %d while animating, %d dropped; render median %.1f ms, p95 %.1f ms (frame-histogram.txt; recorded, not judged in QEMU)",
		frames, animated, missed, pct(0.5), pct(0.95))
}
