package main

import (
	"bytes"
	"errors"
	"flag"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync"
	"time"

	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/image"
)

// cmdQemu boots a composed image headless with its serial console on stdio.
// With --test it logs in as root, runs the Gate 1 checks and powers off.
func cmdQemu(args []string, stdout, stderr io.Writer) error {
	fs := flag.NewFlagSet("qemu", flag.ContinueOnError)
	test := fs.Bool("test", false, "log in, run checks, power off (needs --password)")
	password := fs.String("password", "", "root password the image was composed with")
	mem := fs.String("m", "2048", "memory in MiB")
	pos, err := parse(fs, args)
	if err != nil {
		return err
	}
	if len(pos) != 1 {
		return errors.New("usage: kalpa qemu [--test --password PW] pc|aarch64")
	}
	root, err := repoRoot()
	if err != nil {
		return err
	}
	im, err := image.Load(filepath.Join(root, imagePath(pos[0])))
	if err != nil {
		return err
	}
	if im.Boot.Method != image.BootUEFI {
		return fmt.Errorf("%s boots through %s firmware, which QEMU can't emulate; use the aarch64 image for ARM", im.Name, im.Boot.Method)
	}
	src := filepath.Join(outDir(root), "images", im.Name, im.Name+".raw")
	work := filepath.Join(outDir(root), "work", "qemu-"+im.Name)
	os.RemoveAll(work)
	if err := os.MkdirAll(work, 0o755); err != nil {
		return err
	}
	disk := filepath.Join(work, "disk.raw")
	// A fresh copy every run, with 16 GiB of free space for the root partition
	// systemd-repart creates on first boot.
	if err := exec.Command("cp", "--sparse=always", src, disk).Run(); err != nil {
		return fmt.Errorf("copy %s: %w (compose it first)", src, err)
	}
	if fi, err := os.Stat(disk); err == nil {
		os.Truncate(disk, fi.Size()+16<<30)
	}
	var qargs []string
	switch im.Arch {
	case "x86_64":
		vars := filepath.Join(work, "OVMF_VARS.fd")
		if err := exec.Command("cp", "/usr/share/OVMF/OVMF_VARS_4M.fd", vars).Run(); err != nil {
			return errors.New("OVMF not found in the build container")
		}
		qargs = []string{"qemu-system-x86_64", "-machine", "q35", "-cpu", "max", "-smp", "4", "-m", *mem,
			"-drive", "if=pflash,format=raw,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.fd",
			"-drive", "if=pflash,format=raw,file=" + vars}
	case "aarch64":
		code := filepath.Join(work, "AAVMF_CODE.fd")
		vars := filepath.Join(work, "AAVMF_VARS.fd")
		if exec.Command("cp", "/usr/share/AAVMF/AAVMF_CODE.fd", code).Run() != nil || exec.Command("cp", "/usr/share/AAVMF/AAVMF_VARS.fd", vars).Run() != nil {
			return errors.New("AAVMF not found in the build container")
		}
		qargs = []string{"qemu-system-aarch64", "-machine", "virt", "-cpu", "max", "-smp", "4", "-m", *mem,
			"-drive", "if=pflash,format=raw,readonly=on,file=" + code,
			"-drive", "if=pflash,format=raw,file=" + vars}
	}
	serial := map[string]string{"x86_64": "ttyS0", "aarch64": "ttyAMA0"}[im.Arch]
	qargs = append(qargs,
		"-drive", "file="+disk+",format=raw,if=virtio",
		"-nic", "user,model=virtio-net-pci",
		"-device", "virtio-rng-pci",
		// First-boot answers as systemd credentials, so nothing waits on
		// the (headless) screen; on real hardware the questions show there.
		"-smbios", "type=11,value=io.systemd.credential:firstboot.timezone=UTC",
		"-smbios", "type=11,value=io.systemd.credential:firstboot.locale=C.UTF-8",
		"-smbios", "type=11,value=io.systemd.credential:firstboot.keymap=us",
		// QEMU runs headless: make the serial port /dev/console for this run
		// (systemd-stub appends this to the image's command line).
		"-smbios", "type=11,value=io.systemd.stub.kernel-cmdline-extra=console=tty0 console="+serial+",,115200", // ",," is a literal comma to QEMU
		"-nographic", "-serial", "mon:stdio", "-no-reboot")
	if !*test {
		cmd := exec.Command(qargs[0], qargs[1:]...)
		cmd.Stdin, cmd.Stdout, cmd.Stderr = os.Stdin, stdout, stderr
		fmt.Fprintln(stderr, "QEMU: Ctrl-A X quits")
		return cmd.Run()
	}
	if *password == "" {
		return errors.New("--test needs --password (the --root-password the image was composed with)")
	}
	return qemuTest(qargs, *password, stdout)
}

// console scans QEMU's serial output while copying it to the log.
type console struct {
	mu     sync.Mutex
	buf    bytes.Buffer
	out    io.Writer
	exited bool // QEMU is gone: stop waiting
}

func (c *console) Write(p []byte) (int, error) {
	c.mu.Lock()
	c.buf.Write(p)
	c.mu.Unlock()
	return c.out.Write(p)
}

func (c *console) waitFor(s string, from int, timeout time.Duration) (int, error) {
	pos, _, err := c.waitForAny([]string{s}, from, timeout)
	return pos, err
}

// waitForAny waits for the earliest of several strings after from and returns
// the position just past it and its index.
func (c *console) waitForAny(ss []string, from int, timeout time.Duration) (int, int, error) {
	deadline := time.Now().Add(timeout)
	for time.Now().Before(deadline) {
		c.mu.Lock()
		b := c.buf.Bytes()
		best, which := -1, -1
		if from < len(b) {
			for k, s := range ss {
				if i := bytes.Index(b[from:], []byte(s)); i >= 0 && (best < 0 || i < best) {
					best, which = i, k
				}
			}
		}
		exited := c.exited
		c.mu.Unlock()
		if which >= 0 {
			return from + best + len(ss[which]), which, nil
		}
		if exited {
			return from, -1, fmt.Errorf("QEMU exited while waiting for %q", ss)
		}
		time.Sleep(200 * time.Millisecond)
	}
	return from, -1, fmt.Errorf("timed out after %s waiting for %q", timeout, ss)
}

func qemuTest(qargs []string, password string, stdout io.Writer) error {
	cmd := exec.Command(qargs[0], qargs[1:]...)
	in, err := cmd.StdinPipe()
	if err != nil {
		return err
	}
	con := &console{out: stdout}
	cmd.Stdout, cmd.Stderr = con, con
	if err := cmd.Start(); err != nil {
		return err
	}
	done := make(chan error, 1)
	go func() {
		err := cmd.Wait()
		con.mu.Lock()
		con.exited = true
		con.mu.Unlock()
		done <- err
	}()
	fail := func(err error) error {
		cmd.Process.Kill()
		<-done
		return err
	}
	start := time.Now()
	// On first boot systemd-firstboot asks for a timezone, locale and so on;
	// skip each question (empty answer) until the login prompt shows.
	var pos int
	deadline := time.Now().Add(15 * time.Minute)
	for {
		i, which, err := con.waitForAny([]string{"login:", "empty to skip): "}, pos, time.Until(deadline))
		if err != nil {
			return fail(err)
		}
		pos = i
		if which == 0 {
			break
		}
		time.Sleep(300 * time.Millisecond)
		io.WriteString(in, "\n")
	}
	fmt.Fprintf(stdout, "\n[kalpa qemu] login prompt after %s (emulated)\n", time.Since(start).Round(time.Second))
	time.Sleep(2 * time.Second)
	io.WriteString(in, "root\n")
	if pos, err = con.waitFor("Password:", pos, time.Minute); err != nil {
		return fail(err)
	}
	io.WriteString(in, password+"\n")
	if pos, err = con.waitFor("# ", pos, 2*time.Minute); err != nil {
		return fail(err)
	}
	checks := []string{
		"uname -a",
		"cat /etc/os-release",
		"findmnt -no SOURCE,FSTYPE,OPTIONS /", "findmnt -no SOURCE,FSTYPE,OPTIONS /usr",
		"lsblk -o NAME,SIZE,FSTYPE,PARTLABEL",
		"systemctl is-system-running --wait",
		"systemctl --failed --no-legend",
		"networkctl list --no-legend",
		"ip -br addr",
		"ping -c 3 -W 3 10.0.2.2",
		"resolvectl query kernel.org",
		"systemd-analyze",
		"journalctl -b -p warning --no-pager -o short-monotonic | tail -n 60",
	}
	for _, c := range checks {
		io.WriteString(in, "echo '### "+c+"'; "+c+"\n")
		time.Sleep(300 * time.Millisecond)
	}
	// The quotes keep the typed command from matching the marker.
	io.WriteString(in, "echo '### all checks' 'ran'\n")
	if _, err = con.waitFor("### all checks ran", pos, 5*time.Minute); err != nil {
		return fail(err)
	}
	io.WriteString(in, "poweroff\n")
	select {
	case <-done:
	case <-time.After(3 * time.Minute):
		return fail(errors.New("did not power off"))
	}
	out := con.buf.String()
	if strings.Contains(out, "Kernel panic") {
		return errors.New("kernel panic during the run")
	}
	if strings.Contains(out, "[FAILED]") || strings.Contains(out, "FAILED \x1b") || strings.Contains(out, "\x1b[0;1;31mFAILED") {
		return errors.New("a unit failed during boot (see [FAILED] in the log)")
	}
	return nil
}
