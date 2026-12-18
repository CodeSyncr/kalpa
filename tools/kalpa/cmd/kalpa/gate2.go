package main

import (
	"bytes"
	"crypto/rand"
	"encoding/base64"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"strings"
	"time"

	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/bootfmt"
	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/image"
)

// kalpa gate2 IMAGE: the Phase 2 gate (PHASES.md) end to end in QEMU, on one
// persistent disk, against a local kalpa-server:
//
//  1. update N -> N+1: the slot flips, /var is untouched
//  2. a broken N+2 (failing health check) rolls back to N+1 on its own
//  3. power cut in the middle of an update: N+1 still boots
//  4. tampering: a changed manifest or chunk is refused by kalpad, a changed
//     /usr is refused by dm-verity, a changed UKI by Secure Boot
//
// Every QEMU run ends at a reboot or power-off (-no-reboot), so each "boot"
// below is one QEMU run on the same disk.
func cmdGate2(args []string, stdout, stderr io.Writer) error {
	fs := flag.NewFlagSet("gate2", flag.ContinueOnError)
	secure := fs.Bool("secure-boot", false, "run with Secure Boot on (Kalpa's keys only) and test a tampered UKI")
	password := fs.String("password", "kalpa", "root password for the test images")
	pos, err := parse(fs, args)
	if err != nil {
		return err
	}
	if len(pos) != 1 {
		return errors.New("usage: kalpa gate2 [--secure-boot] pc|aarch64")
	}
	root, err := repoRoot()
	if err != nil {
		return err
	}
	im, err := image.Load(filepath.Join(root, imagePath(pos[0])))
	if err != nil {
		return err
	}
	g := &gate{tag: "gate2", root: root, im: im, arg: pos[0], secure: *secure, password: *password, out: stdout,
		work: filepath.Join(outDir(root), "work", "gate2-"+im.Name)}
	g.store = filepath.Join(g.work, "updates")
	g.disk = filepath.Join(g.work, "disk.raw")
	os.RemoveAll(g.work)
	if err := os.MkdirAll(g.work, 0o755); err != nil {
		return err
	}
	base := time.Now().UTC().Format("20060102.1504")
	for i := 1; i <= 5; i++ {
		g.v = append(g.v, fmt.Sprintf("%s%02d", base, i))
	}
	stop, err := g.startServer()
	if err != nil {
		return err
	}
	defer stop()
	start := time.Now()
	err = g.run()
	g.logf("\n==== gate 2 on %s: %s in %s", im.Name, map[bool]string{true: "PASS", false: "FAIL"}[err == nil], time.Since(start).Round(time.Second))
	for _, r := range g.results {
		g.logf("  %s", r)
	}
	return err
}

type gate struct {
	tag                                    string // log prefix: gate2, gate3
	root, arg, work, store, disk, password string
	gl                                     bool     // a GL display (virtio-gpu 3D) instead of -nographic
	qemuExtra                              []string // more devices for every boot
	env                                    []string // added to QEMU's environment
	im                                     *image.Image
	secure                                 bool
	native                                 bool   // QEMU on the Mac's own CPU (Apple hypervisor), not in the build container
	mem                                    string // MiB; default 2048
	cmdline                                string // kernel arguments for every boot, in place of the serial console default
	out                                    io.Writer
	v                                      []string // test versions N..N+4
	results                                []string
	boots                                  int
}

func (g *gate) logf(format string, a ...any) { fmt.Fprintf(g.out, format+"\n", a...) }

func (g *gate) pass(format string, a ...any) {
	r := "PASS  " + fmt.Sprintf(format, a...)
	g.results = append(g.results, r)
	g.logf("[%s] %s", g.tag, r)
}

func (g *gate) kalpa(args ...string) error {
	self, err := os.Executable()
	if err != nil {
		self = "kalpa"
	}
	cmd := exec.Command(self, args...)
	cmd.Stdout, cmd.Stderr = g.out, g.out
	return cmd.Run()
}

// release composes version v (with extra packages) and publishes it.
func (g *gate) release(v string, extra ...string) error {
	add := append([]string{"kalpa-test-firstboot"}, extra...)
	if err := g.kalpa("compose", g.arg, "--root-password", g.password, "--version", v,
		"--update-server", "http://10.0.2.2:8090/v1", "--channel", "gate", "--add", strings.Join(add, ",")); err != nil {
		return fmt.Errorf("compose %s: %w", v, err)
	}
	return g.kalpa("publish", g.arg, "--channel", "gate", "--store", g.store)
}

func (g *gate) startServer() (func(), error) {
	os.MkdirAll(g.store, 0o755)
	cmd := exec.Command("kalpa-server")
	key := make([]byte, 32)
	if _, err := rand.Read(key); err != nil {
		return nil, err
	}
	cmd.Env = append(os.Environ(), "KALPA_UPDATES="+g.store, "PORT=8090", "APP_ENV=production",
		"APP_KEY=base64:"+base64.StdEncoding.EncodeToString(key))
	logf, _ := os.Create(filepath.Join(g.work, "server.log"))
	cmd.Stdout, cmd.Stderr = logf, logf
	if err := cmd.Start(); err != nil {
		return nil, fmt.Errorf("kalpa-server: %w (is it in the build container?)", err)
	}
	for i := 0; i < 50; i++ {
		if r, err := http.Get("http://127.0.0.1:8090/v1/channels"); err == nil {
			r.Body.Close()
			return func() { cmd.Process.Kill(); cmd.Wait(); logf.Close() }, nil
		}
		time.Sleep(200 * time.Millisecond)
	}
	cmd.Process.Kill()
	return nil, errors.New("kalpa-server did not start")
}

// vm is one QEMU run on the gate's disk.
type vm struct {
	g    *gate
	con  *console
	in   io.WriteCloser
	cmd  *exec.Cmd
	done chan error
	pos  int
	n    int
}

func (g *gate) boot() (*vm, error) {
	g.boots++
	mem := g.mem
	if mem == "" {
		mem = "2048"
	}
	qargs, err := firmwareArgs(g.root, g.im, filepath.Join(g.work, "fw"), mem, g.secure, g.native)
	if err != nil {
		return nil, err
	}
	serial := map[string]string{"x86_64": "ttyS0", "aarch64": "ttyAMA0"}[g.im.Arch]
	cmdline := "console=tty0 console=" + serial + ",,115200"
	if g.cmdline != "" {
		cmdline = g.cmdline
	}
	qargs = append(qargs,
		"-drive", "file="+g.disk+",format=raw,if=virtio",
		"-nic", "user,model=virtio-net-pci",
		"-device", "virtio-rng-pci",
		// Without Secure Boot, systemd-stub takes this extra; with it, the
		// image's own command line already has a serial console.
		"-smbios", "type=11,value=io.systemd.stub.kernel-cmdline-extra="+cmdline,
		"-serial", "mon:stdio", "-no-reboot")
	if g.gl {
		qargs = append(qargs, "-display", "sdl,gl=on")
	} else {
		qargs = append(qargs, "-nographic")
	}
	qargs = append(qargs, g.qemuExtra...)
	logf, err := os.OpenFile(filepath.Join(g.work, fmt.Sprintf("boot-%02d.log", g.boots)), os.O_CREATE|os.O_WRONLY|os.O_TRUNC, 0o644)
	if err != nil {
		return nil, err
	}
	v := &vm{g: g, con: &console{out: logf}, done: make(chan error, 1)}
	v.cmd = exec.Command(qargs[0], qargs[1:]...)
	v.cmd.Env = append(os.Environ(), g.env...)
	if v.in, err = v.cmd.StdinPipe(); err != nil {
		return nil, err
	}
	v.cmd.Stdout, v.cmd.Stderr = v.con, v.con
	if err := v.cmd.Start(); err != nil {
		return nil, err
	}
	go func() {
		err := v.cmd.Wait()
		v.con.mu.Lock()
		v.con.exited = true
		v.con.mu.Unlock()
		logf.Close()
		v.done <- err
	}()
	g.logf("[%s] boot %d (log %s)", g.tag, g.boots, filepath.Base(logf.Name()))
	return v, nil
}

func (v *vm) kill() {
	v.cmd.Process.Kill()
	<-v.done
}

// alive reports an error, with the console's last lines, once QEMU has exited.
func (v *vm) alive() error {
	v.con.mu.Lock()
	exited, tail := v.con.exited, lastLines(escRe.ReplaceAllString(v.con.buf.String(), ""), 4)
	v.con.mu.Unlock()
	if exited {
		return fmt.Errorf("boot %d: QEMU exited unexpectedly: %s", v.g.boots, tail)
	}
	return nil
}

// waitExit waits for QEMU to end (the guest rebooted or powered off).
func (v *vm) waitExit(d time.Duration) error {
	select {
	case <-v.done:
		return nil
	case <-time.After(d):
		v.kill()
		return fmt.Errorf("boot %d: still running after %s", v.g.boots, d)
	}
}

// login waits for the login prompt (answering first-boot questions) and logs
// in. It returns false if QEMU exits first.
func (v *vm) login() (bool, error) {
	for {
		i, which, err := v.con.waitForAny([]string{"login:", "empty to skip): "}, v.pos, 15*time.Minute)
		if err != nil {
			if v.con.exited {
				return false, nil
			}
			v.kill()
			return false, fmt.Errorf("boot %d: %w", v.g.boots, err)
		}
		v.pos = i
		if which == 0 {
			break
		}
		time.Sleep(300 * time.Millisecond)
		io.WriteString(v.in, "\n")
	}
	time.Sleep(2 * time.Second)
	io.WriteString(v.in, "root\n")
	// A boot that reboots itself (failing health check) can go down at any
	// point here; that is "rebooted before login", not an error.
	var err error
	if v.pos, err = v.con.waitFor("Password:", v.pos, time.Minute); err != nil {
		if v.con.exited {
			return false, nil
		}
		return false, err
	}
	io.WriteString(v.in, v.g.password+"\n")
	if v.pos, err = v.con.waitFor("# ", v.pos, 2*time.Minute); err != nil {
		if v.con.exited {
			return false, nil
		}
		return false, err
	}
	return true, nil
}

var escRe = regexp.MustCompile(`\x1b\][^\x07\x1b]*(\x07|\x1b\\)|\x1b\[[0-9;:?]*[a-zA-Z]|\r`)

// sh runs a shell command in the guest and returns its output.
func (v *vm) sh(cmd string, d time.Duration) (string, error) {
	v.n++
	s, e := fmt.Sprintf("@@S%d@@", v.n), fmt.Sprintf("@@E%d@@", v.n)
	// The quotes split the markers, so the echoed command line can't match them.
	fmt.Fprintf(v.in, "echo '@@S%d''@@'; %s; echo '@@E%d''@@'\n", v.n, cmd, v.n)
	from := v.pos
	a, err := v.con.waitFor(s, from, d)
	if err != nil {
		return "", fmt.Errorf("boot %d: %q: %w", v.g.boots, cmd, err)
	}
	b, err := v.con.waitFor(e, a, d)
	if err != nil {
		return "", fmt.Errorf("boot %d: %q: %w", v.g.boots, cmd, err)
	}
	v.pos = b
	v.con.mu.Lock()
	out := string(v.con.buf.Bytes()[a : b-len(e)])
	v.con.mu.Unlock()
	return strings.TrimSpace(escRe.ReplaceAllString(out, "")), nil
}

type status struct{ version, slot string }

func (v *vm) status() (status, error) {
	out, err := v.sh("kalpad status", time.Minute)
	if err != nil {
		return status{}, err
	}
	var st status
	for _, l := range strings.Split(out, "\n") {
		if f := strings.Fields(l); len(f) == 2 {
			switch f[0] {
			case "version:":
				st.version = f[1]
			case "slot:":
				st.slot = f[1]
			}
		}
	}
	if st.version == "" {
		return st, fmt.Errorf("boot %d: kalpad status: %s", v.g.boots, out)
	}
	return st, nil
}

// waitBlessed waits until systemd-boot's counter is gone from the entry.
func (v *vm) waitBlessed(slot string) error {
	for i := 0; i < 60; i++ {
		out, _ := v.sh("ls /boot/EFI/Linux", 30*time.Second)
		if strings.Contains(out, "kalpa-"+slot+".efi") {
			return nil
		}
		time.Sleep(5 * time.Second)
	}
	out, _ := v.sh("systemctl status kalpa-health.service systemd-bless-boot.service --no-pager | tail -n 30", time.Minute)
	return fmt.Errorf("boot %d: slot %s never blessed:\n%s", v.g.boots, slot, out)
}

func (g *gate) run() error {
	// N: the image the machine starts with.
	if err := g.release(g.v[0]); err != nil {
		return err
	}
	src := filepath.Join(outDir(g.root), "images", g.im.Name, g.im.Name+".raw")
	if err := exec.Command("cp", "--sparse=always", src, g.disk).Run(); err != nil {
		return err
	}
	fi, _ := os.Stat(g.disk)
	os.Truncate(g.disk, fi.Size()+16<<30)
	if err := g.release(g.v[1]); err != nil { // N+1 on the server
		return err
	}

	// 1. N -> N+1.
	v, err := g.boot()
	if err != nil {
		return err
	}
	if _, err := v.login(); err != nil {
		return err
	}
	st, err := v.status()
	if err != nil {
		return err
	}
	if st.version != g.v[0] || st.slot != "a" {
		return fmt.Errorf("first boot runs %s from slot %s, want %s from a", st.version, st.slot, g.v[0])
	}
	marker := fmt.Sprintf("gate2-%d", time.Now().UnixNano())
	parts, _ := v.sh("ls /dev/disk/by-partlabel | tr '\\n' ' '", time.Minute)
	if !strings.Contains(parts, "kalpa-usr-b") || !strings.Contains(parts, "kalpa-usr-b-v") {
		return fmt.Errorf("first boot did not create slot B: %s", parts)
	}
	v.sh("mkdir -p /var/lib/gate2 && echo "+marker+" > /var/lib/gate2/marker && sync", time.Minute)
	t0 := time.Now()
	out, err := v.sh("kalpad update 2>&1", 30*time.Minute)
	if err != nil || !strings.Contains(out, "ready in slot b") {
		return fmt.Errorf("update to %s: %v\n%s", g.v[1], err, out)
	}
	applied := time.Since(t0).Round(time.Second)
	io.WriteString(v.in, "reboot\n")
	if err := v.waitExit(5 * time.Minute); err != nil {
		return err
	}
	if v, err = g.boot(); err != nil {
		return err
	}
	if _, err := v.login(); err != nil {
		return err
	}
	if st, err = v.status(); err != nil {
		return err
	}
	if st.version != g.v[1] || st.slot != "b" {
		return fmt.Errorf("after the update: %s from slot %s, want %s from b", st.version, st.slot, g.v[1])
	}
	got, _ := v.sh("cat /var/lib/gate2/marker", time.Minute)
	if got != marker {
		return fmt.Errorf("/var changed across the update: marker %q, want %q", got, marker)
	}
	if err := v.waitBlessed("b"); err != nil {
		return err
	}
	g.pass("update %s -> %s: slot a -> b, /var marker intact, health checks passed and the entry was blessed (apply took %s, budget 60 s)", g.v[0], g.v[1], applied)

	// 2. Broken N+2 rolls back.
	if err := g.release(g.v[2], "kalpa-test-broken"); err != nil {
		return err
	}
	if out, err := v.sh("kalpad update 2>&1", 30*time.Minute); err != nil || !strings.Contains(out, "ready in slot a") {
		return fmt.Errorf("update to broken %s: %v\n%s", g.v[2], err, out)
	}
	io.WriteString(v.in, "reboot\n")
	if err := v.waitExit(5 * time.Minute); err != nil {
		return err
	}
	tries := 0
	for {
		if tries > 6 {
			return errors.New("never fell back from the broken release")
		}
		if v, err = g.boot(); err != nil {
			return err
		}
		ok, err := v.login()
		if err != nil {
			return err
		}
		if !ok { // rebooted before the login prompt
			tries++
			continue
		}
		if st, err = v.status(); err != nil {
			if v.con.exited { // the health check rebooted it under us
				tries++
				continue
			}
			return err
		}
		if st.version == g.v[2] {
			tries++
			// The health check fails and reboots this boot.
			if err := v.waitExit(10 * time.Minute); err != nil {
				return fmt.Errorf("broken release did not reboot itself: %w", err)
			}
			continue
		}
		break
	}
	if st.version != g.v[1] || st.slot != "b" {
		return fmt.Errorf("after the broken update: %s from slot %s, want %s from b", st.version, st.slot, g.v[1])
	}
	esp, _ := v.sh("ls /boot/EFI/Linux | tr '\\n' ' '", time.Minute)
	if !strings.Contains(esp, "kalpa-a+0-3.efi") {
		return fmt.Errorf("the broken entry is not marked bad (0 tries left): %s", esp)
	}
	g.pass("broken %s (failing health check) booted %d times, then systemd-boot fell back to %s on its own (ESP: %s)", g.v[2], tries, g.v[1], strings.TrimSpace(esp))

	// 3. Power cut mid-update.
	if err := g.release(g.v[3]); err != nil {
		return err
	}
	fmt.Fprintf(v.in, "kalpad update 2>&1\n")
	if _, err := v.con.waitFor("writing usr: 30%", v.pos, 30*time.Minute); err != nil {
		return fmt.Errorf("update to %s never got going: %w", g.v[3], err)
	}
	v.kill()
	g.logf("[gate2] pulled the power during the update")
	if v, err = g.boot(); err != nil {
		return err
	}
	if _, err := v.login(); err != nil {
		return err
	}
	if st, err = v.status(); err != nil {
		return err
	}
	if st.version != g.v[1] || st.slot != "b" {
		return fmt.Errorf("after the power cut: %s from slot %s, want %s from b", st.version, st.slot, g.v[1])
	}
	esp, _ = v.sh("ls /boot/EFI/Linux | tr '\\n' ' '", time.Minute)
	g.pass("power cut during the update to %s: %s still boots from slot b (half-written slot a has no boot entry: %s)", g.v[3], g.v[1], strings.TrimSpace(esp))
	if out, err := v.sh("kalpad update 2>&1", 30*time.Minute); err != nil || !strings.Contains(out, "ready in slot a") {
		return fmt.Errorf("retrying the update: %v\n%s", err, out)
	}
	io.WriteString(v.in, "reboot\n")
	v.waitExit(5 * time.Minute)
	if v, err = g.boot(); err != nil {
		return err
	}
	if _, err := v.login(); err != nil {
		return err
	}
	if st, err = v.status(); err != nil || st.version != g.v[3] || st.slot != "a" {
		return fmt.Errorf("after retrying: %+v %v", st, err)
	}
	if err := v.waitBlessed("a"); err != nil {
		return err
	}
	g.pass("the retried update completed: %s from slot a", g.v[3])

	// 4. Tampering.
	if err := g.release(g.v[4]); err != nil {
		return err
	}
	mpath := filepath.Join(g.store, "gate", g.im.Name, g.im.Arch, "manifest.json")
	orig, err := os.ReadFile(mpath)
	if err != nil {
		return err
	}
	os.WriteFile(mpath, bytes.Replace(orig, []byte(g.v[4]), []byte(g.v[4]+"9"), 1), 0o644)
	out, _ = v.sh("kalpad update 2>&1; echo rc=$?", 5*time.Minute)
	os.WriteFile(mpath, orig, 0o644)
	if !strings.Contains(out, "manifest refused") || strings.Contains(out, "rc=0") {
		return fmt.Errorf("a tampered manifest was not refused:\n%s", out)
	}
	g.pass("tampered manifest refused by kalpad: %s", firstLine(out, "manifest refused"))

	chunk, restore, err := g.corruptNewChunk()
	if err != nil {
		return err
	}
	out, _ = v.sh("kalpad update 2>&1; echo rc=$?", 30*time.Minute)
	restore()
	if !strings.Contains(out, "failed its hash check") || strings.Contains(out, "rc=0") {
		return fmt.Errorf("a tampered chunk (%s) was not refused:\n%s", chunk[:12], out)
	}
	g.pass("tampered chunk refused by kalpad: %s", firstLine(out, "hash check"))

	// A good update to slot b, then flip a byte of /usr on the disk.
	if out, err := v.sh("kalpad update 2>&1", 30*time.Minute); err != nil || !strings.Contains(out, "ready in slot b") {
		return fmt.Errorf("update to %s: %v\n%s", g.v[4], err, out)
	}
	io.WriteString(v.in, "poweroff\n")
	v.waitExit(5 * time.Minute)
	if err := g.flipUsrByte("kalpa-usr-b", 1024); err != nil { // the EROFS superblock
		return err
	}
	tries = 0
	for {
		if tries > 6 {
			return errors.New("never fell back from the tampered slot")
		}
		if v, err = g.boot(); err != nil {
			return err
		}
		ok, err := v.login()
		if err != nil {
			return err
		}
		if !ok {
			tries++
			continue
		}
		if st, err = v.status(); err != nil {
			return err
		}
		break
	}
	if st.version != g.v[3] || st.slot != "a" {
		return fmt.Errorf("after tampering with slot b: %s from slot %s, want %s from a", st.version, st.slot, g.v[3])
	}
	verr := g.grepBoots("is corrupted", "verity: Invalid argument", "can't find valid")
	g.pass("tampered /usr in slot b refused (%d failed tries, %s), fell back to %s", tries, verr, g.v[3])

	if g.secure {
		return g.tamperUKI(v) // powers v off itself
	}
	io.WriteString(v.in, "poweroff\n")
	v.waitExit(5 * time.Minute)
	return nil
}

// corruptNewChunk damages a chunk of the latest release that the running
// release doesn't have, so kalpad must download it.
func (g *gate) corruptNewChunk() (string, func(), error) {
	read := func(v string) (map[string]bool, []string, error) {
		b, err := os.ReadFile(filepath.Join(g.store, "releases", g.im.Name, g.im.Arch, v, "manifest.json"))
		if err != nil {
			return nil, nil, err
		}
		var m struct {
			Usr struct {
				Chunks []struct{ SHA256 string } `json:"chunks"`
			} `json:"usr"`
		}
		if err := json.Unmarshal(b, &m); err != nil {
			return nil, nil, err
		}
		set := map[string]bool{}
		var list []string
		for _, c := range m.Usr.Chunks {
			set[c.SHA256] = true
			list = append(list, c.SHA256)
		}
		return set, list, nil
	}
	old, _, err := read(g.v[3])
	if err != nil {
		return "", nil, err
	}
	_, cur, err := read(g.v[4])
	if err != nil {
		return "", nil, err
	}
	for _, sha := range cur {
		if old[sha] {
			continue
		}
		p := filepath.Join(g.store, "chunks", sha[:2], sha+".zst")
		orig, err := os.ReadFile(p)
		if err != nil {
			return "", nil, err
		}
		bad := append([]byte{}, orig...)
		bad[len(bad)/2] ^= 0xff
		os.WriteFile(p, bad, 0o644)
		return sha, func() { os.WriteFile(p, orig, 0o644) }, nil
	}
	return "", nil, errors.New("the new release shares every chunk with the old one")
}

func (g *gate) partition(label string) (bootfmt.PartInfo, error) {
	f, err := os.Open(g.disk)
	if err != nil {
		return bootfmt.PartInfo{}, err
	}
	defer f.Close()
	parts, err := bootfmt.ReadGPT(f)
	if err != nil {
		return bootfmt.PartInfo{}, err
	}
	for _, p := range parts {
		if p.Label == label {
			return p, nil
		}
	}
	return bootfmt.PartInfo{}, fmt.Errorf("no partition %s", label)
}

func (g *gate) flipUsrByte(label string, off int64) error {
	p, err := g.partition(label)
	if err != nil {
		return err
	}
	f, err := os.OpenFile(g.disk, os.O_RDWR, 0)
	if err != nil {
		return err
	}
	defer f.Close()
	b := make([]byte, 1)
	f.ReadAt(b, p.Start+off)
	b[0] ^= 0x01
	_, err = f.WriteAt(b, p.Start+off)
	g.logf("[gate2] flipped one bit of %s at offset %d", label, off)
	return err
}

// tamperUKI changes one byte inside the pending slot's UKI on the ESP and
// checks that the firmware refuses it and the machine keeps the old release.
func (g *gate) tamperUKI(v *vm) error {
	// Put a fresh N+4 into slot b (its entry was used up by the verity test).
	if out, err := v.sh("kalpad update 2>&1", 30*time.Minute); err != nil || !strings.Contains(out, "ready in slot b") {
		return fmt.Errorf("update for the UKI test: %v\n%s", err, out)
	}
	io.WriteString(v.in, "poweroff\n")
	v.waitExit(5 * time.Minute)
	esp, err := g.partition("ESP")
	if err != nil {
		return err
	}
	img := fmt.Sprintf("%s@@%d", g.disk, esp.Start)
	tmp := filepath.Join(g.work, "uki.efi")
	if out, err := exec.Command("mcopy", "-n", "-i", img, "::/EFI/Linux/kalpa-b+3.efi", tmp).CombinedOutput(); err != nil {
		return fmt.Errorf("mcopy out: %v %s", err, out)
	}
	b, _ := os.ReadFile(tmp)
	i := bytes.Index(b, []byte("usrhash="))
	if i < 0 {
		return errors.New("no command line in the UKI")
	}
	b[i+8] ^= 0x01 // a different verity root hash: what an attacker would change
	os.WriteFile(tmp, b, 0o644)
	if out, err := exec.Command("mcopy", "-o", "-i", img, tmp, "::/EFI/Linux/kalpa-b+3.efi").CombinedOutput(); err != nil {
		return fmt.Errorf("mcopy in: %v %s", err, out)
	}
	g.logf("[gate2] changed the verity root hash inside slot b's signed UKI")
	// The firmware refuses the entry and systemd-boot reboots (QEMU exits:
	// -no-reboot) until the entry's tries run out and slot a boots again.
	var vv *vm
	var st status
	refused := 0
	for {
		if refused > 6 {
			return errors.New("never fell back from the tampered UKI")
		}
		if vv, err = g.boot(); err != nil {
			return err
		}
		ok, err := vv.login()
		if err != nil {
			return err
		}
		if !ok {
			refused++
			continue
		}
		if st, err = vv.status(); err != nil {
			return err
		}
		break
	}
	if st.version != g.v[3] || st.slot != "a" {
		return fmt.Errorf("after tampering with slot b's UKI: %s from slot %s, want %s from a", st.version, st.slot, g.v[3])
	}
	denied := g.grepBoots("Access denied", "Access Denied", "Security Violation")
	if refused == 0 || denied == "no matching log line" {
		return fmt.Errorf("the tampered UKI was never refused by the firmware (%d reboots, %s)", refused, denied)
	}
	g.pass("tampered UKI refused by Secure Boot %d times (%s); %s kept running from slot a", refused, denied, g.v[3])
	io.WriteString(vv.in, "poweroff\n")
	vv.waitExit(5 * time.Minute)
	return nil
}

// grepBoots returns the first boot-log line holding one of the needles.
func (g *gate) grepBoots(needles ...string) string {
	logs, _ := filepath.Glob(filepath.Join(g.work, "boot-*.log"))
	for i := len(logs) - 1; i >= 0; i-- {
		b, _ := os.ReadFile(logs[i])
		for _, l := range strings.Split(escRe.ReplaceAllString(string(b), ""), "\n") {
			for _, n := range needles {
				if i := strings.Index(l, n); i >= 0 {
					// Menu redraws share the line; keep the message itself.
					if e := strings.LastIndex(l[:i], "Error"); i > 120 && e >= 0 {
						l = l[e:]
					}
					return strings.TrimSpace(l)
				}
			}
		}
	}
	return "no matching log line"
}

func firstLine(s, needle string) string {
	for _, l := range strings.Split(s, "\n") {
		if strings.Contains(l, needle) {
			return strings.TrimSpace(l)
		}
	}
	return ""
}
