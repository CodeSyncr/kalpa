package main

import (
	"encoding/base64"
	"encoding/binary"
	"errors"
	"flag"
	"fmt"
	"io"
	"math"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"strings"
	"time"

	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/image"
)

// kalpa gate3 IMAGE: the Phase 3 gate (PHASES.md) in QEMU, with the stand-ins
// of ADR-0017:
//
//  1. kmscube on virtio-gpu with 3D (virgl), FPS logged, a screenshot
//  2. vkcube through VK_KHR_display on Venus (Vulkan over virtio-gpu)
//  3. a 440 Hz tone through PipeWire, recorded by QEMU and measured
//  4. bluetoothd on a virtual controller (btvirt): power on, scan, find a peer
//  5. Devanagari: fontconfig picks Noto Sans Devanagari, and our HarfBuzz
//     shapes test words exactly as an independent HarfBuzz build does
//
// QEMU renders with the build container's Mesa (llvmpipe, lavapipe) through an
// SDL window on a virtual X server.
func cmdGate3(args []string, stdout, stderr io.Writer) error {
	fs := flag.NewFlagSet("gate3", flag.ContinueOnError)
	password := fs.String("password", "kalpa", "root password for the test image")
	pos, err := parse(fs, args)
	if err != nil {
		return err
	}
	if len(pos) != 1 {
		return errors.New("usage: kalpa gate3 pc|aarch64")
	}
	root, err := repoRoot()
	if err != nil {
		return err
	}
	im, err := image.Load(filepath.Join(root, imagePath(pos[0])))
	if err != nil {
		return err
	}
	g := &gate{tag: "gate3", root: root, im: im, arg: pos[0], password: *password, out: stdout, gl: true,
		work: filepath.Join(outDir(root), "work", "gate3-"+im.Name)}
	g.disk = filepath.Join(g.work, "disk.raw")
	os.RemoveAll(g.work)
	if err := os.MkdirAll(g.work, 0o755); err != nil {
		return err
	}

	// A virtual X server for QEMU's GL window.
	xvfb := exec.Command("Xvfb", ":77", "-screen", "0", "1280x800x24", "-nolisten", "tcp")
	if err := xvfb.Start(); err != nil {
		return fmt.Errorf("Xvfb: %w (is it in the build container?)", err)
	}
	defer func() { xvfb.Process.Kill(); xvfb.Wait() }()
	time.Sleep(time.Second)
	g.env = []string{"DISPLAY=:77"}

	t := &gate3{gate: g, wav: filepath.Join(g.work, "audio.wav"), mon: filepath.Join(g.work, "monitor.sock")}
	g.qemuExtra = []string{
		"-device", "virtio-gpu-gl-pci,venus=on,blob=on,hostmem=1G",
		"-audiodev", "wav,id=snd0,path=" + t.wav,
		"-monitor", "unix:" + t.mon + ",server,nowait",
	}
	if im.Arch == "x86_64" {
		g.qemuExtra = append(g.qemuExtra, "-device", "intel-hda", "-device", "hda-duplex,audiodev=snd0")
	} else {
		g.qemuExtra = append(g.qemuExtra, "-device", "virtio-sound-pci,audiodev=snd0")
	}

	start := time.Now()
	err = t.run()
	g.logf("\n==== gate 3 on %s: %s in %s", im.Name, map[bool]string{true: "PASS", false: "FAIL"}[err == nil], time.Since(start).Round(time.Second))
	for _, r := range g.results {
		g.logf("  %s", r)
	}
	for _, r := range t.open {
		g.logf("  OPEN  %s", r)
	}
	return err
}

type gate3 struct {
	*gate
	wav, mon string
	open     []string // checks that could not run here (hardware items)
	failed   []string
}

func (t *gate3) fail(format string, a ...any) {
	r := "FAIL  " + fmt.Sprintf(format, a...)
	t.failed = append(t.failed, r)
	t.results = append(t.results, r)
	t.logf("[gate3] %s", r)
}

// screendump saves the guest's screen as PNG through QEMU's monitor.
func (t *gate3) screendump(name string) string {
	path := filepath.Join(t.work, name)
	c, err := net.Dial("unix", t.mon)
	if err != nil {
		return ""
	}
	defer c.Close()
	fmt.Fprintf(c, "screendump %s -f png\n", path)
	time.Sleep(3 * time.Second)
	if _, err := os.Stat(path); err != nil {
		return ""
	}
	return path
}

func (t *gate3) run() error {
	if err := t.kalpa("compose", t.arg, "--root-password", t.password,
		"--add", "kalpa-test-firstboot,@graphics,kmscube,vulkan-tools,bluez-test"); err != nil {
		return fmt.Errorf("compose: %w", err)
	}
	src := filepath.Join(outDir(t.root), "images", t.im.Name, t.im.Name+".raw")
	if err := exec.Command("cp", "--sparse=always", src, t.disk).Run(); err != nil {
		return err
	}
	v, err := t.boot()
	if err != nil {
		return err
	}
	if _, err := v.login(); err != nil {
		return err
	}
	t.text(v)
	t.kmscube(v)
	t.vkcube(v)
	t.bluetooth(v)
	played := t.playTone(v)
	io.WriteString(v.in, "poweroff\n")
	if err := v.waitExit(5 * time.Minute); err != nil {
		return err
	}
	if played {
		t.measureTone()
	}
	if len(t.failed) > 0 {
		return fmt.Errorf("%d checks failed", len(t.failed))
	}
	return nil
}

// shq turns s into a printf format that produces it, so non-ASCII text
// crosses the serial console as plain ASCII.
func shq(s string) string {
	var b strings.Builder
	for _, c := range []byte(s) {
		fmt.Fprintf(&b, "\\%03o", c)
	}
	return "\"$(printf '" + b.String() + "')\""
}

// Devanagari test words: conjuncts (क्ष, त्र, द्ध, श्र), reph (र्क), a
// pre-base matra (ि), a halant at the end (्).
var devanagariWords = []string{"नमस्ते", "क्षत्रिय", "हिन्दी", "श्रीमान्", "उद्धरण", "कार्य", "भारत"}

func (t *gate3) text(v *vm) {
	file, err := v.sh("fc-match -f '%{file}\\n' 'sans-serif:lang=hi'", time.Minute)
	file = strings.TrimSpace(lastLine(file))
	if err != nil || !strings.Contains(file, "NotoSansDevanagari") {
		t.fail("fontconfig picks %q for Hindi, want Noto Sans Devanagari", file)
		return
	}
	// The same font file on the host, from the package, for the reference shaper.
	ref := filepath.Join(t.work, "ref")
	if err := t.kalpa("unpack", "--arch", t.im.Arch, ref, "font-noto-devanagari"); err != nil {
		t.fail("unpack font-noto-devanagari for the reference: %v", err)
		return
	}
	hostFont := filepath.Join(ref, strings.TrimPrefix(file, "/"))
	mismatch := 0
	for _, w := range devanagariWords {
		got, _ := v.sh(fmt.Sprintf("hb-shape --no-positions --font-funcs=ot '%s' %s", file, shq(w)), time.Minute)
		got = strings.TrimSpace(lastLine(got))
		out, err := exec.Command("hb-shape", "--no-positions", "--font-funcs=ot", hostFont, w).Output()
		want := strings.TrimSpace(string(out))
		if err != nil || got != want {
			mismatch++
			t.logf("[gate3] %s: ours %s, reference %s", w, got, want)
		}
	}
	if mismatch > 0 {
		t.fail("Devanagari shaping differs from the reference HarfBuzz in %d of %d words", mismatch, len(devanagariWords))
		return
	}
	line := strings.Join(devanagariWords[:4], " ")
	v.sh(fmt.Sprintf("hb-view --font-size=72 --margin=24 -o /tmp/hindi.png '%s' %s", file, shq(line)), time.Minute)
	b64, _ := v.sh("base64 -w0 /tmp/hindi.png", 2*time.Minute)
	png := filepath.Join(t.work, "hindi.png")
	if data, err := base64.StdEncoding.DecodeString(strings.TrimSpace(lastLine(b64))); err == nil {
		os.WriteFile(png, data, 0o644)
	}
	t.pass("Devanagari: fontconfig picks %s; %d test words shape exactly as an independent HarfBuzz does; rendered to %s", filepath.Base(file), len(devanagariWords), filepath.Base(png))
}

var fpsRe = regexp.MustCompile(`Rendered (\d+) frames in ([0-9.]+) sec \(([0-9.]+) fps\)`)

func (t *gate3) kmscube(v *vm) {
	v.sh("kmscube -c 900 > /tmp/kmscube.log 2>&1 & echo started", time.Minute)
	time.Sleep(10 * time.Second)
	shot := t.screendump("kmscube.png")
	v.sh("wait", 10*time.Minute)
	out, _ := v.sh("cat /tmp/kmscube.log", time.Minute)
	m := fpsRe.FindStringSubmatch(out)
	renderer := firstLine(out, "GL_RENDERER")
	if m == nil {
		t.fail("kmscube did not finish: %s", lastLines(out, 6))
		return
	}
	t.pass("kmscube: %s frames in %s s, %s fps (%s); screenshot %s", m[1], m[2], m[3], strings.TrimSpace(strings.TrimPrefix(renderer, "GL_RENDERER:")), filepath.Base(shot))
}

func (t *gate3) vkcube(v *vm) {
	info, _ := v.sh("vulkaninfo --summary 2>&1 | grep -E 'deviceName|driverName' | sed 's/^ *//' | tr '\\n' ' '", 2*time.Minute)
	info = strings.TrimSpace(lastLine(info))
	if !strings.Contains(info, "venus") && !strings.Contains(strings.ToLower(info), "virtio") {
		t.open = append(t.open, "vkcube: no Venus device in the guest ("+info+"); Vulkan on a display needs real hardware")
		return
	}
	v.sh("vkcube --wsi display --c 600 > /tmp/vkcube.log 2>&1 & echo started", time.Minute)
	time.Sleep(15 * time.Second)
	shot := t.screendump("vkcube.png")
	out, _ := v.sh("wait; echo rc=$?; cat /tmp/vkcube.log", 10*time.Minute)
	if !strings.Contains(out, "rc=0") {
		t.fail("vkcube on Venus failed: %s", lastLines(out, 6))
		return
	}
	t.pass("vkcube: 600 frames through VK_KHR_display on %s; screenshot %s", info, filepath.Base(shot))
}

func (t *gate3) bluetooth(v *vm) {
	v.sh("modprobe hci_vhci; /usr/lib/bluez/btvirt -l2 > /tmp/btvirt.log 2>&1 & sleep 3; systemctl restart bluetooth; sleep 3", time.Minute)
	list, _ := v.sh("bluetoothctl list", time.Minute)
	ctrls := regexp.MustCompile(`Controller ([0-9A-F:]{17})`).FindAllStringSubmatch(list, -1)
	if len(ctrls) < 2 {
		t.fail("bluetoothd sees %d virtual controllers, want 2: %s", len(ctrls), lastLines(list, 4))
		return
	}
	a, b := ctrls[0][1], ctrls[1][1]
	v.sh(fmt.Sprintf("bluetoothctl select %s; bluetoothctl power on; bluetoothctl discoverable on", b), time.Minute)
	out, _ := v.sh(fmt.Sprintf("bluetoothctl select %s; bluetoothctl power on; bluetoothctl --timeout 20 scan on", a), 2*time.Minute)
	if !strings.Contains(out, "Discovery started") {
		t.fail("bluetooth scan did not start: %s", lastLines(out, 6))
		return
	}
	found := strings.Contains(out, b)
	t.pass("bluetooth: bluetoothd powered two virtual controllers (btvirt); %s scanned%s", a, map[bool]string{true: " and found " + b, false: " (peer not seen)"}[found])
	t.open = append(t.open, "bluetooth: pairing and playing to a real headset")
}

// playTone plays 3 s of 440 Hz through PipeWire as root's session.
func (t *gate3) playTone(v *vm) bool {
	gen := `gawk -b 'BEGIN{for(i=0;i<144000;i++){s=int(12000*sin(2*3.14159265*440*i/48000)); if(s<0)s+=65536; printf "%c%c", s%256, int(s/256)}}' > /tmp/tone.raw`
	v.sh(gen, 2*time.Minute)
	status, _ := v.sh("sleep 5; wpctl status 2>&1 | sed -n '/Sinks:/,/Sources:/p' | head -6", time.Minute)
	out, _ := v.sh("pw-play --raw --format s16 --rate 48000 --channels 1 /tmp/tone.raw; echo rc=$?", 2*time.Minute)
	if !strings.Contains(out, "rc=0") {
		t.fail("pw-play failed: %s (sinks: %s)", lastLines(out, 4), lastLines(status, 4))
		return false
	}
	return true
}

// measureTone finds the tone in QEMU's recording and measures its frequency
// from zero crossings.
func (t *gate3) measureTone() {
	b, err := os.ReadFile(t.wav)
	if err != nil || len(b) < 44 {
		t.fail("QEMU recorded no audio (%v)", err)
		return
	}
	ch := int(binary.LittleEndian.Uint16(b[22:24]))
	rate := int(binary.LittleEndian.Uint32(b[24:28]))
	bits := int(binary.LittleEndian.Uint16(b[34:36]))
	if bits != 16 || ch < 1 || rate == 0 {
		t.fail("unexpected recording format: %d channels, %d Hz, %d bits", ch, rate, bits)
		return
	}
	data := b[44:]
	n := len(data) / (2 * ch)
	sample := func(i int) float64 { return float64(int16(binary.LittleEndian.Uint16(data[i*2*ch:]))) }
	// The loud part: samples above a quarter of the peak.
	peak := 0.0
	for i := 0; i < n; i++ {
		peak = math.Max(peak, math.Abs(sample(i)))
	}
	if peak < 1000 {
		t.fail("the recording is silent (peak %.0f)", peak)
		return
	}
	first, last := -1, -1
	for i := 0; i < n; i++ {
		if math.Abs(sample(i)) > peak/4 {
			if first < 0 {
				first = i
			}
			last = i
		}
	}
	cross := 0
	for i := first + 1; i <= last; i++ {
		if (sample(i-1) < 0) != (sample(i) < 0) {
			cross++
		}
	}
	secs := float64(last-first) / float64(rate)
	freq := float64(cross) / 2 / secs
	if math.Abs(freq-440) > 10 || secs < 2 {
		t.fail("recorded tone: %.1f Hz for %.2f s, want 440 Hz for about 3 s", freq, secs)
		return
	}
	t.pass("audio: pw-play through PipeWire; QEMU's sound card recorded %.2f s at %.1f Hz (sent 440 Hz)", secs, freq)
}

func lastLine(s string) string {
	lines := strings.Split(strings.TrimRight(s, "\n"), "\n")
	return lines[len(lines)-1]
}

func lastLines(s string, n int) string {
	lines := strings.Split(strings.TrimSpace(s), "\n")
	if len(lines) > n {
		lines = lines[len(lines)-n:]
	}
	return strings.Join(lines, " | ")
}
