package main

import (
	"bytes"
	"errors"
	"flag"
	"fmt"
	"io"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"sync"
	"syscall"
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
	hw := fs.Bool("hardware", false, "PC only: boot from a 16 GB USB stick next to an empty NVMe disk, Intel e1000e network, a screen (screenshot saved)")
	secure := fs.Bool("secure-boot", false, "Secure Boot on, with only Kalpa's keys (keys/secureboot) enrolled")
	extra := fs.String("cmdline", "", "kernel arguments to add for this run (debugging; ignored under Secure Boot)")
	native := fs.Bool("native", false, "macOS, aarch64 image: run on this Mac's own CPU (Apple hypervisor), screen in a Mac window; needs brew install qemu")
	vnc := fs.Bool("vnc", false, "PC only: the --hardware machine with its screen on vnc://localhost:5900 (password kalpa), to use yourself")
	headless := fs.Bool("headless", false, "with --native: no Mac window; the screen is still there for the monitor's screendump, and the serial console is a socket (for scripts)")
	screen := fs.String("screen", "auto", "with --native: the virtual screen's size, one the virtual GPU offers (auto: the largest that fits this Mac's screen)")
	fullscreen := fs.Bool("fullscreen", false, "with --native: run full screen (Ctrl-Cmd-F leaves); the default on a Retina screen")
	pos, err := parse(fs, args)
	if err != nil {
		return err
	}
	if *vnc {
		if *test {
			return errors.New("--vnc is for using the machine yourself; drop --test")
		}
		*hw = true
	}
	if len(pos) != 1 {
		return errors.New("usage: kalpa qemu [--test --password PW] [--hardware | --vnc] pc|aarch64")
	}
	root, err := repoRoot()
	if err != nil {
		return err
	}
	im, err := image.Load(filepath.Join(root, imagePath(pos[0])))
	if err != nil {
		return err
	}
	if *hw && im.Arch != "x86_64" {
		return errors.New("--hardware is for the pc image")
	}
	if *native && (runtime.GOOS != "darwin" || im.Arch != "aarch64") {
		return errors.New("--native runs the aarch64 image on a Mac with Apple silicon")
	}
	if *headless && !*native {
		return errors.New("--headless goes with --native")
	}
	var xres, yres int
	zoom := *fullscreen
	if *native {
		if xres, yres, zoom, err = nativeScreen(*screen, *fullscreen, *headless, stderr); err != nil {
			return err
		}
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
	if *native {
		// The image lives in the Docker volume; stream it out.
		if err := exportTo(root, filepath.Join("images", im.Name, im.Name+".raw"), disk); err != nil {
			return err
		}
	} else if err := exec.Command("cp", "--sparse=always", src, disk).Run(); err != nil {
		return fmt.Errorf("copy %s: %w (compose it first)", src, err)
	}
	if fi, err := os.Stat(disk); err == nil {
		if *hw {
			os.Truncate(disk, 16_000_000_000) // a "16 GB" stick
		} else {
			os.Truncate(disk, fi.Size()+16<<30)
		}
	}
	nvme := filepath.Join(work, "nvme.raw")
	if *hw {
		f, err := os.Create(nvme)
		if err != nil {
			return err
		}
		f.Truncate(64 << 30) // the PC's own disk: empty, and must stay that way
		f.Close()
	}
	qargs, err := firmwareArgs(root, im, work, *mem, *secure, *native)
	if err != nil {
		return err
	}
	serial := map[string]string{"x86_64": "ttyS0", "aarch64": "ttyAMA0"}[im.Arch]
	// First-boot answers as systemd credentials, so nothing waits on the
	// headless screen; on real hardware the questions show there.
	creds := []string{
		"-smbios", "type=11,value=io.systemd.credential:firstboot.timezone=UTC",
		"-smbios", "type=11,value=io.systemd.credential:firstboot.locale=C.UTF-8",
		"-smbios", "type=11,value=io.systemd.credential:firstboot.keymap=us",
	}
	monitor := filepath.Join(work, "monitor.sock")
	if *hw {
		// Like the real test: USB stick on xHCI, an NVMe internal disk, an
		// Intel NIC, a VGA screen as /dev/console (the image's own cmdline).
		qargs = append(qargs,
			"-device", "qemu-xhci,id=xhci",
			"-drive", "if=none,id=stick,format=raw,file="+disk,
			"-device", "usb-storage,bus=xhci.0,drive=stick,removable=on",
			"-drive", "if=none,id=internal,format=raw,file="+nvme,
			"-device", "nvme,serial=KALPATEST0001,drive=internal",
			"-device", "usb-kbd,bus=xhci.0",
			"-nic", "user,model=e1000e",
			"-vga", "std",
			"-monitor", "unix:"+monitor+",server=on,wait=off")
		if *vnc {
			// No first-boot answers: you get the questions on the screen,
			// as on a real PC.
			qargs = append(qargs, "-vnc", "0.0.0.0:0,password=on")
		} else {
			qargs = append(qargs, "-display", "none")
			qargs = append(qargs, creds...)
		}
	} else if *native && !*test {
		// A Mac window as the screen, USB keyboard and mouse. The monitor and
		// QMP sockets take screenshots and send input (see
		// docs/desktop-preview.md); the serial port (this terminal or log)
		// gets the boot messages and a login prompt. The screen is left as the
		// image's command line has it: a desktop image shows only its logo
		// until the desktop (ADR-0019), so the first-boot answers come as
		// credentials, with this Mac's time zone.
		// The Mac window keeps suggesting its own size to the guest (it starts
		// at 640x480), so the session is pinned to the chosen size at scale 1
		// (systemd.setenv reaches every service). In a window the guest is
		// shown 1:1 and the window follows its size; full screen scales it.
		pin := fmt.Sprintf(" systemd.setenv=KALPA_MODE=%dx%d systemd.setenv=KALPA_SCALE=1", xres, yres)
		display := []string{"-display", "cocoa"}
		if zoom {
			display = []string{"-display", "cocoa,zoom-to-fit=on,full-screen=on"}
		}
		// Sound plays through the Mac. Output only, so macOS never asks to use
		// the microphone; without a window it goes nowhere.
		sound := "coreaudio"
		if *headless {
			display = []string{"-display", "none"}
			sound = "none"
		}
		// The disk file may sit on a drive that drops out while the Mac
		// sleeps: on a host read or write error the VM pauses instead of
		// handing the error to the guest (which then breaks its file
		// systems), and watchDisk resumes it once the file answers again.
		qargs = append(qargs,
			"-drive", "file="+disk+",format=raw,if=virtio,werror=stop,rerror=stop",
			"-qmp", "unix:"+filepath.Join(work, "qmp-watch.sock")+",server=on,wait=off",
			"-nic", "user,model=virtio-net-pci",
			"-device", "virtio-rng-pci",
			"-device", fmt.Sprintf("virtio-gpu-pci,xres=%d,yres=%d", xres, yres),
			"-device", "qemu-xhci", "-device", "usb-kbd", "-device", "usb-tablet",
			"-audiodev", sound+",id=sound", "-device", "intel-hda", "-device", "hda-output,audiodev=sound",
			"-monitor", "unix:"+monitor+",server=on,wait=off",
			"-qmp", "unix:"+filepath.Join(work, "qmp.sock")+",server=on,wait=off",
			"-smbios", "type=11,value=io.systemd.stub.kernel-cmdline-extra=console="+serial+",,115200"+pin+qemuEscape(" "+*extra))
		qargs = append(qargs, display...)
		qargs = append(qargs, nativeCreds(macTimezone())...)
	} else {
		qargs = append(qargs,
			"-drive", "file="+disk+",format=raw,if=virtio",
			"-nic", "user,model=virtio-net-pci",
			"-device", "virtio-rng-pci")
		qargs = append(qargs, creds...)
		// Headless: make the serial port /dev/console for this run
		// (systemd-stub appends this to the image's command line).
		qargs = append(qargs, "-smbios", "type=11,value=io.systemd.stub.kernel-cmdline-extra=console=tty0 console="+serial+",,115200"+qemuEscape(" "+*extra), // ",," is a literal comma to QEMU
			"-nographic")
	}
	if *headless {
		sock := filepath.Join(work, "serial.sock")
		qargs = append(qargs, "-serial", "unix:"+sock+",server=on,wait=off", "-no-reboot")
		fmt.Fprintf(stderr, "Headless: monitor %s, QMP %s, serial console %s\n", monitor, filepath.Join(work, "qmp.sock"), sock)
	} else {
		qargs = append(qargs, "-serial", "mon:stdio", "-no-reboot")
	}
	if !*test {
		cmd := exec.Command(qargs[0], qargs[1:]...)
		cmd.Stdin, cmd.Stdout, cmd.Stderr = os.Stdin, stdout, stderr
		if err := cmd.Start(); err != nil {
			return err
		}
		if *native {
			// Keep the Mac (and its disks) awake while the VM runs.
			if c := exec.Command("caffeinate", "-i", "-m", "-s", "-w", fmt.Sprint(cmd.Process.Pid)); c.Start() == nil {
				go c.Wait()
			}
			go watchDisk(filepath.Join(work, "qmp-watch.sock"), disk, stderr)
			if !*headless {
				fmt.Fprintf(stderr, "Screen: %dx%d. Option-Space opens Kalpa Bar; Cmd shortcuts reach Kalpa while the pointer is over its window.\n", xres, yres)
			}
		}
		if *vnc {
			// QEMU takes a VNC password only through its monitor.
			time.Sleep(2 * time.Second)
			if err := monitorCmd(monitor, "change vnc password kalpa"); err != nil {
				cmd.Process.Kill()
				return fmt.Errorf("setting the VNC password: %w", err)
			}
			fmt.Fprintln(stderr, "Screen: open vnc://localhost:5900 (password: kalpa). The machine stops when you power it off.")
		}
		fmt.Fprintln(stderr, "QEMU: Ctrl-A X quits")
		return cmd.Wait()
	}
	if *password == "" {
		return errors.New("--test needs --password (the --root-password the image was composed with)")
	}
	opt := testOptions{}
	if *hw {
		opt.monitor = monitor
		opt.screenshot = filepath.Join(outDir(root), "images", im.Name, "screen.png")
		opt.checks = []string{
			"cat /proc/cmdline",
			"lsblk -o NAME,TRAN,SIZE,FSTYPE,PARTLABEL,MOUNTPOINTS",
			"ls /sys/class/net/*/device/driver -l | sed 's|.*/||'",
			"dmesg | grep -iE 'usb-storage|uas|nvme|e1000e' | head -n 12",
		}
	}
	if err := qemuTest(qargs, *password, stdout, opt); err != nil {
		return err
	}
	if *hw {
		// The internal disk must still be untouched (no blocks written).
		if used, err := allocatedBytes(nvme); err != nil || used != 0 {
			return fmt.Errorf("the internal NVMe disk was written to (%d bytes allocated)", used)
		}
		fmt.Fprintf(stdout, "\n[kalpa qemu] internal NVMe disk untouched (0 bytes written)\n[kalpa qemu] screen saved to %s\n", opt.screenshot)
	}
	return nil
}

type testOptions struct {
	monitor    string   // QEMU monitor socket, for the screenshot
	screenshot string   // where to save the screen once the login prompt shows
	checks     []string // extra checks
}

// monitorCmd sends one command to QEMU's human monitor.
func monitorCmd(sock, cmd string) error {
	c, err := net.Dial("unix", sock)
	if err != nil {
		return err
	}
	defer c.Close()
	c.SetDeadline(time.Now().Add(10 * time.Second))
	io.WriteString(c, cmd+"\n")
	time.Sleep(time.Second)
	buf := make([]byte, 4096)
	c.Read(buf) // banner and echo
	return nil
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

func qemuTest(qargs []string, password string, stdout io.Writer, opt testOptions) error {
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
	if opt.screenshot != "" {
		time.Sleep(5 * time.Second) // let the getty on tty1 draw
		os.Remove(opt.screenshot)
		if err := monitorCmd(opt.monitor, "screendump "+opt.screenshot+" -f png"); err != nil {
			return fail(fmt.Errorf("screenshot: %w", err))
		}
	}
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
		"bootctl status --no-pager 2>/dev/null | grep -E 'Secure Boot|Current Entry|Default Entry|Boot counting|tries' ; true",
		"journalctl -b -p warning --no-pager -o short-monotonic | tail -n 60",
	}
	checks = append(opt.checks, checks...)
	for _, c := range checks {
		io.WriteString(in, "echo '### "+strings.ReplaceAll(c, "'", `'\''`)+"'; "+c+"\n")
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

// allocatedBytes is how much of a sparse file has been written.
func allocatedBytes(p string) (int64, error) {
	fi, err := os.Stat(p)
	if err != nil {
		return 0, err
	}
	st, ok := fi.Sys().(*syscall.Stat_t)
	if !ok {
		return 0, errors.New("no block count")
	}
	return st.Blocks * 512, nil
}

// qemuEscape doubles commas, which QEMU option values use as separators.
func qemuEscape(s string) string { return strings.ReplaceAll(strings.TrimRight(s, " "), ",", ",,") }

// kalpaOwnerGUID owns Kalpa's entries in the firmware key databases.
const kalpaOwnerGUID = "4b616c70-614f-5320-8000-6b616c706100"

// enrollKeys writes firmware variables with Kalpa's PK, KEK and db enrolled
// (no Microsoft keys) and Secure Boot on.
func enrollKeys(root, in, out string) error {
	k := filepath.Join(root, "keys", "secureboot")
	if _, err := os.Stat(filepath.Join(k, "db.crt")); err != nil {
		return errors.New("no Secure Boot keys: kalpa keygen --secureboot keys/secureboot, then compose again")
	}
	cmd := exec.Command("virt-fw-vars", "--input", in, "--output", out,
		"--set-pk", kalpaOwnerGUID, filepath.Join(k, "PK.crt"),
		"--add-kek", kalpaOwnerGUID, filepath.Join(k, "KEK.crt"),
		"--add-db", kalpaOwnerGUID, filepath.Join(k, "db.crt"),
		"--no-microsoft", "--secure-boot")
	if b, err := cmd.CombinedOutput(); err != nil {
		return fmt.Errorf("virt-fw-vars: %v\n%s", err, b)
	}
	return nil
}

// firmwareArgs starts a QEMU command line: machine, CPU, memory and UEFI
// firmware (with Kalpa's keys enrolled when secure).
func firmwareArgs(root string, im *image.Image, work, mem string, secure, native bool) ([]string, error) {
	var qargs []string
	if err := os.MkdirAll(work, 0o755); err != nil {
		return nil, err
	}
	switch im.Arch {
	case "x86_64":
		vars := filepath.Join(work, "OVMF_VARS.fd")
		code, machine := "/usr/share/OVMF/OVMF_CODE_4M.fd", "q35"
		if secure {
			code, machine = "/usr/share/OVMF/OVMF_CODE_4M.secboot.fd", "q35,smm=on"
			if err := enrollKeys(root, "/usr/share/OVMF/OVMF_VARS_4M.fd", vars); err != nil {
				return nil, err
			}
		} else if err := exec.Command("cp", "/usr/share/OVMF/OVMF_VARS_4M.fd", vars).Run(); err != nil {
			return nil, errors.New("OVMF not found in the build container")
		}
		qargs = []string{"qemu-system-x86_64", "-machine", machine, "-cpu", "max", "-smp", "4", "-m", mem,
			"-drive", "if=pflash,format=raw,readonly=on,file=" + code,
			"-drive", "if=pflash,format=raw,file=" + vars}
		if secure {
			qargs = append(qargs, "-global", "driver=cfi.pflash01,property=secure,value=on")
		}
	case "aarch64":
		code := filepath.Join(work, "AAVMF_CODE.fd")
		vars := filepath.Join(work, "AAVMF_VARS.fd")
		fwCode, fwVars := "/usr/share/AAVMF/AAVMF_CODE.fd", "/usr/share/AAVMF/AAVMF_VARS.fd"
		if secure {
			fwCode = "/usr/share/AAVMF/AAVMF_CODE.secboot.fd"
		}
		if native {
			fwCode, fwVars = "/opt/homebrew/share/qemu/edk2-aarch64-code.fd", "/opt/homebrew/share/qemu/edk2-arm-vars.fd"
		}
		copyVars := func() error { return exec.Command("cp", fwVars, vars).Run() }
		if secure {
			copyVars = func() error { return enrollKeys(root, fwVars, vars) }
		}
		if exec.Command("cp", fwCode, code).Run() != nil || copyVars() != nil {
			if native {
				return nil, errors.New("QEMU's UEFI firmware not found: brew install qemu")
			}
			return nil, errors.New("AAVMF not found in the build container")
		}
		cpu := []string{"-cpu", "max"}
		if native {
			cpu = []string{"-accel", "hvf", "-cpu", "host"} // the M1 itself, not emulated
		}
		qargs = append(append([]string{"qemu-system-aarch64", "-machine", "virt"}, cpu...), "-smp", "4", "-m", mem,
			"-drive", "if=pflash,format=raw,readonly=on,file="+code,
			"-drive", "if=pflash,format=raw,file="+vars)
	}
	return qargs, nil
}
