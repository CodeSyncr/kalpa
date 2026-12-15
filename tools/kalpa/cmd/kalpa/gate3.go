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
	"strconv"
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
	venus := fs.Bool("venus", false, "give the guest Venus (Vulkan over virtio-gpu); off by default, see below")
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

	// A virtual X server for QEMU's GL window. It keeps its screen as a file
	// in the work folder (-fbdir), for screenshots QEMU can't take itself.
	xvfb := exec.Command("Xvfb", ":77", "-screen", "0", "1280x800x24", "-nolisten", "tcp", "-fbdir", g.work)
	if err := xvfb.Start(); err != nil {
		return fmt.Errorf("Xvfb: %w (is it in the build container?)", err)
	}
	defer func() { xvfb.Process.Kill(); xvfb.Wait() }()
	time.Sleep(time.Second)
	g.env = []string{"DISPLAY=:77"}

	t := &gate3{gate: g, wav: filepath.Join(g.work, "audio.wav"), mon: filepath.Join(g.work, "monitor.sock"), xfb: filepath.Join(g.work, "Xvfb_screen0")}
	// Venus is off unless asked for: with the build container's QEMU and
	// virglrenderer, venus=on breaks QEMU's X connection as the firmware
	// starts (virglrenderer's render server), and the guest never gets past
	// the UEFI banner. Without it, vkcube is an open hardware item and the
	// gate records the guest's vulkaninfo instead (ADR-0017).
	gpu := "virtio-gpu-gl-pci"
	if *venus {
		gpu += ",venus=on,blob=on,hostmem=1G"
	}
	g.qemuExtra = []string{
		"-device", gpu,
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
	xfb      string   // Xvfb's screen, an X window dump
	open     []string // checks that could not run here (hardware items)
	failed   []string
}

func (t *gate3) fail(format string, a ...any) {
	r := "FAIL  " + fmt.Sprintf(format, a...)
	t.failed = append(t.failed, r)
	t.results = append(t.results, r)
	t.logf("[gate3] %s", r)
}

// screendump saves the guest's screen as PNG through QEMU's monitor. QEMU
// can't read back a GL display ("no surface"), so then it takes QEMU's window
// from the virtual X screen instead.
func (t *gate3) screendump(name string) string {
	path := filepath.Join(t.work, name)
	c, err := net.Dial("unix", t.mon)
	if err != nil {
		return ""
	}
	defer c.Close()
	fmt.Fprintf(c, "screendump %s -f png\n", path)
	time.Sleep(3 * time.Second)
	if _, err := os.Stat(path); err == nil {
		return path
	}
	c.SetReadDeadline(time.Now().Add(time.Second))
	reply, _ := io.ReadAll(c)
	why := "no reply"
	if m := regexp.MustCompile(`Error: [^\r\n(]*`).FindString(escRe.ReplaceAllString(string(reply), "")); m != "" {
		why = strings.TrimSpace(m)
	}
	if err := xwdToPNG(t.xfb, path); err != nil {
		t.logf("[gate3] screendump %s: QEMU: %s; X screen: %v", name, why, err)
		return ""
	}
	t.logf("[gate3] screendump %s: from the X screen (QEMU: %s)", name, why)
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
	// Room for what systemd-repart adds on first boot (slot b, /var), as in gate2.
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
	// A check that kills QEMU (the display going away, say) must stop the
	// gate there, not leave the rest to fail against a dead VM.
	for _, check := range []func(*vm){t.text, t.kmscube, t.vkcube, t.bluetooth} {
		if err := v.alive(); err != nil {
			return err
		}
		check(v)
	}
	if err := v.alive(); err != nil {
		return err
	}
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
	// kmscube quits ("user interrupted!") as soon as its stdin is readable, and
	// on the serial shell that is the gate's next command. A FIFO opened
	// read-write never becomes readable.
	v.sh("rm -f /tmp/kin; mkfifo /tmp/kin; kmscube -c 900 0<>/tmp/kin > /tmp/kmscube.log 2>&1 & echo started", time.Minute)
	time.Sleep(10 * time.Second)
	shot := t.screendump("kmscube.png")
	v.sh("wait", 10*time.Minute)
	out, _ := v.sh("cat /tmp/kmscube.log", time.Minute)
	// kmscube reports every couple of seconds; the run is the sum.
	var frames int
	var secs float64
	for _, r := range fpsRe.FindAllStringSubmatch(out, -1) {
		n, _ := strconv.Atoi(r[1])
		d, _ := strconv.ParseFloat(r[2], 64)
		frames += n
		secs += d
	}
	var m []string
	if frames > 0 && !strings.Contains(out, "user interrupted") {
		m = []string{"", strconv.Itoa(frames), fmt.Sprintf("%.1f", secs), fmt.Sprintf("%.1f", float64(frames)/secs)}
	}
	renderer := strings.Trim(strings.TrimSpace(strings.TrimPrefix(strings.TrimSpace(firstLine(out, "renderer:")), "renderer:")), `"`)
	if shot == "" {
		shot = "none (QEMU's screendump failed)"
	}
	if m == nil {
		t.fail("kmscube did not finish: %s", lastLines(out, 6))
		return
	}
	t.pass("kmscube: %s frames in %s s, %s fps (%s); screenshot %s", m[1], m[2], m[3], renderer, filepath.Base(shot))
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
		diag, _ := v.sh("bluetoothctl --timeout 5 mgmt.info 2>&1 | head -12; cat /sys/class/bluetooth/hci*/uevent; dmesg | grep -i -E 'bluetooth|hci' | tail -6; busctl tree org.bluez 2>&1 | head -6; cat /tmp/btvirt.log; lsmod | grep -E '^(bluetooth|hci_vhci)'; ls /sys/class/bluetooth; systemctl is-active bluetooth; journalctl -b -u bluetooth -n 5 --no-pager", time.Minute)
		t.fail("bluetoothd sees %d virtual controllers, want 2: %s | %s", len(ctrls), lastLines(list, 4), strings.ReplaceAll(lastLines(diag, 30), "\n", " / "))
		return
	}
	a, b := ctrls[0][1], ctrls[1][1]
	// One bluetoothctl session per controller: "select" lasts only for the
	// session, so separate calls would all act on the default controller.
	on, _ := v.sh(fmt.Sprintf(`{ echo "select %s"; echo "power on"; echo "discoverable on"; sleep 3; } | bluetoothctl 2>&1`, b), time.Minute)
	if !strings.Contains(on, "Changing discoverable on succeeded") {
		t.fail("bluetooth: %s did not power on and become discoverable: %s", b, lastLines(on, 6))
		return
	}
	out, _ := v.sh(fmt.Sprintf(`{ echo "select %s"; echo "power on"; echo "scan on"; sleep 20; echo "devices"; sleep 1; } | bluetoothctl 2>&1`, a), 2*time.Minute)
	if !strings.Contains(out, "Discovery started") {
		t.fail("bluetooth scan did not start: %s", lastLines(out, 6))
		return
	}
	if !regexp.MustCompile(`Device ` + regexp.QuoteMeta(b)).MatchString(out) {
		t.fail("bluetooth: %s scanned but did not find %s: %s", a, b, lastLines(out, 6))
		return
	}
	t.pass("bluetooth: bluetoothd powered two virtual controllers (btvirt); %s scanned and found %s", a, b)
	t.open = append(t.open, "bluetooth: pairing and playing to a real headset")
}

// playTone plays 3 s of 440 Hz through PipeWire in an ordinary user's
// session. PipeWire's units refuse root (ConditionUser=!root), so the gate
// makes a user with systemd-sysusers, lets its session start without a login
// (linger), and runs the players as that user with systemd-run.
func (t *gate3) playTone(v *vm) bool {
	gen := `gawk -b 'BEGIN{for(i=0;i<144000;i++){s=int(12000*sin(2*3.14159265*440*i/48000)); if(s<0)s+=65536; printf "%c%c", s%256, int(s/256)}}' > /tmp/tone.raw; chmod 644 /tmp/tone.raw`
	v.sh(gen, 2*time.Minute)
	v.sh(`mkdir -p /run/sysusers.d; printf 'u kalpa-test - "Gate 3 audio test"\nm kalpa-test audio\n' > /run/sysusers.d/kalpa-test.conf; systemd-sysusers; `+
		`loginctl enable-linger kalpa-test; u=$(id -u kalpa-test); for i in $(seq 60); do [ -S /run/user/$u/pipewire-0 ] && break; sleep 1; done; ls /run/user/$u`, 2*time.Minute)
	as := `systemd-run -q --wait --pipe --uid=kalpa-test -p Environment=XDG_RUNTIME_DIR=/run/user/$(id -u kalpa-test) `
	// WirePlumber can take a while to add the card after PipeWire's socket
	// appears: wait for a default sink rather than a fixed time. New sinks
	// start at 40% on WirePlumber's cubic scale, 6% of the signal, which the
	// silence check below would reject, so turn it up as a person would.
	status, _ := v.sh(`for i in $(seq 90); do `+as+`wpctl inspect @DEFAULT_AUDIO_SINK@ >/dev/null 2>&1 && break; sleep 1; done; echo "sink after ${i}s"; `+
		as+"wpctl set-volume @DEFAULT_AUDIO_SINK@ 1.0; "+as+"wpctl status 2>&1 | sed -n '/Sinks:/,/Sources:/p' | head -6", 3*time.Minute)
	t.logf("[gate3] %s", strings.ReplaceAll(strings.TrimSpace(status), "\n", " / "))
	out, _ := v.sh(as+"pw-play --raw --format s16 --rate 48000 --channels 1 /tmp/tone.raw; echo rc=$?", 2*time.Minute)
	if !strings.Contains(out, "rc=0") {
		diag, _ := v.sh("u=$(id -u kalpa-test); echo uid=$u; loginctl list-users --no-legend; systemctl is-active user@$u.service; systemctl --user -M kalpa-test@ is-active pipewire.socket pipewire.service wireplumber.service; id kalpa-test; cat /proc/asound/cards; ls -l /dev/snd; "+
			"journalctl _SYSTEMD_USER_UNIT=wireplumber.service -n 15 --no-pager -o cat; journalctl _SYSTEMD_USER_UNIT=pipewire.service -n 8 --no-pager -o cat; "+
			as+"wpctl status 2>&1 | head -40", 2*time.Minute)
		t.fail("pw-play failed: %s (sinks: %s) | %s", lastLines(out, 4), lastLines(status, 4), strings.ReplaceAll(lastLines(diag, 75), "\n", " / "))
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
	// Gaps: runs of silence longer than 2 ms inside the tone, where the card
	// ran dry (an underrun). The pitch is measured over the parts with sound,
	// so a gap shows up as a gap, not as a wrong frequency.
	quiet := func(i int) bool { return math.Abs(sample(i)) < peak/50 }
	var gaps []string
	cross, sounding, gapped := 0, 0, 0
	for i := first + 1; i <= last; i++ {
		if quiet(i) {
			j := i
			for j <= last && quiet(j) {
				j++
			}
			if j-i > rate/500 {
				gaps = append(gaps, fmt.Sprintf("%.0f ms at %.2f s", float64(j-i)*1000/float64(rate), float64(i-first)/float64(rate)))
				gapped += j - i
				i = j
				continue
			}
		}
		sounding++
		if (sample(i-1) < 0) != (sample(i) < 0) {
			cross++
		}
	}
	span := float64(last-first) / float64(rate)
	secs := float64(sounding) / float64(rate)
	freq := float64(cross) / 2 / secs
	gapNote := "no gaps"
	if len(gaps) > 0 {
		gapNote = fmt.Sprintf("%d gap(s), %s", len(gaps), strings.Join(gaps, ", "))
	}
	if math.Abs(freq-440) > 10 || secs < 2 || gapped*10 > last-first {
		t.fail("recorded tone: %.1f Hz over %.2f s of sound in %.2f s (%s), want 440 Hz for about 3 s", freq, secs, span, gapNote)
		return
	}
	t.pass("audio: pw-play through PipeWire; QEMU's sound card recorded %.1f Hz (sent 440 Hz) over %.2f s, peak %.0f of 12000, %s", freq, span, peak, gapNote)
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
