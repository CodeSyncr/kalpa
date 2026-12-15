package main

import (
	"bufio"
	"bytes"
	"errors"
	"flag"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"

	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/image"
)

// imagePath turns "pc", "rpi5", "aarch64" or "images/pc.toml" into a repo-relative definition path.
func imagePath(arg string) string {
	if strings.HasSuffix(arg, ".toml") {
		return arg
	}
	if arg == "aarch64" || arg == "arm64" {
		arg = "qemu-aarch64"
	}
	return filepath.Join("images", arg+".toml")
}

// composedImage loads a definition and returns it with its raw image's path
// relative to the output folder (out/ here, /work/out in the build container).
func composedImage(root, arg string) (*image.Image, string, error) {
	im, err := image.Load(filepath.Join(root, imagePath(arg)))
	if err != nil {
		return nil, "", err
	}
	return im, filepath.Join("images", im.Name, im.Name+".raw"), nil
}

// openComposed streams a composed image. On macOS it lives in the kalpa-work
// Docker volume, so it is read through a throwaway container.
func openComposed(root, rel string) (io.ReadCloser, int64, func() error, error) {
	if !needsBuilder() {
		p := filepath.Join(outDir(root), rel)
		f, err := os.Open(p)
		if err != nil {
			return nil, 0, nil, fmt.Errorf("%s: %w (compose it first)", p, err)
		}
		fi, _ := f.Stat()
		return f, fi.Size(), func() error { return nil }, nil
	}
	tag, err := builderImage(root, os.Stderr)
	if err != nil {
		return nil, 0, nil, err
	}
	p := "/work/out/" + filepath.ToSlash(rel)
	out, err := exec.Command("docker", "run", "--rm", "-v", builderVolume+":/work", tag, "stat", "-c", "%s", p).Output()
	if err != nil {
		return nil, 0, nil, fmt.Errorf("%s not found in the %s volume (compose it first)", p, builderVolume)
	}
	size, _ := strconv.ParseInt(strings.TrimSpace(string(out)), 10, 64)
	cmd := exec.Command("docker", "run", "--rm", "-v", builderVolume+":/work", tag, "cat", p)
	cmd.Stderr = os.Stderr
	r, err := cmd.StdoutPipe()
	if err != nil {
		return nil, 0, nil, err
	}
	if err := cmd.Start(); err != nil {
		return nil, 0, nil, err
	}
	return r, size, cmd.Wait, nil
}

// kalpa export T FILE: copy a composed image out (for Raspberry Pi Imager,
// balenaEtcher or UTM).
func cmdExport(args []string, stdout io.Writer) error {
	fs := flag.NewFlagSet("export", flag.ContinueOnError)
	pos, err := parse(fs, args)
	if err != nil {
		return err
	}
	if len(pos) != 2 {
		return errors.New("usage: kalpa export pc|rpi5|aarch64 FILE.raw")
	}
	root, err := repoRoot()
	if err != nil {
		return err
	}
	im, rel, err := composedImage(root, pos[0])
	if err != nil {
		return err
	}
	r, size, wait, err := openComposed(root, rel)
	if err != nil {
		return err
	}
	defer r.Close()
	dst := pos[1]
	if fi, err := os.Stat(dst); err == nil && fi.IsDir() {
		dst = filepath.Join(dst, im.Name+".raw")
	}
	f, err := os.Create(dst)
	if err != nil {
		return err
	}
	n, err := io.Copy(f, r)
	if cerr := f.Close(); err == nil {
		err = cerr
	}
	if werr := wait(); err == nil {
		err = werr
	}
	if err == nil && n != size {
		err = fmt.Errorf("copied %d of %d bytes", n, size)
	}
	if err != nil {
		os.Remove(dst)
		return err
	}
	fmt.Fprintf(stdout, "wrote %s (%d MiB)\n", dst, n>>20)
	return nil
}

// kalpa flash T DEVICE: write a composed image to a removable disk.
func cmdFlash(args []string, stdout io.Writer) error {
	fs := flag.NewFlagSet("flash", flag.ContinueOnError)
	yes := fs.Bool("yes", false, "don't ask for confirmation")
	pos, err := parse(fs, args)
	if err != nil {
		return err
	}
	if len(pos) != 2 {
		return errors.New("usage: kalpa flash pc|rpi5|aarch64 DEVICE   (macOS: /dev/diskN, Linux: /dev/sdX)")
	}
	root, err := repoRoot()
	if err != nil {
		return err
	}
	im, rel, err := composedImage(root, pos[0])
	if err != nil {
		return err
	}
	dev, desc, devSize, err := checkDevice(root, pos[1])
	if err != nil {
		return err
	}
	r, size, wait, err := openComposed(root, rel)
	if err != nil {
		return err
	}
	defer r.Close()
	if devSize > 0 && devSize < size {
		return fmt.Errorf("%s holds %d MiB; %s needs %d MiB", dev, devSize>>20, im.Name, size>>20)
	}
	fmt.Fprintf(stdout, "Write %s (%d MiB) to %s: %s\nEVERYTHING on %s will be erased.\n", im.Name, size>>20, dev, desc, dev)
	if !*yes {
		fmt.Fprintf(stdout, "Type the device name (%s) to continue: ", filepath.Base(dev))
		line, _ := bufio.NewReader(os.Stdin).ReadString('\n')
		if strings.TrimSpace(line) != filepath.Base(dev) {
			return errors.New("cancelled")
		}
	}
	var target string
	var dd []string
	if runtime.GOOS == "darwin" {
		if out, err := exec.Command("diskutil", "unmountDisk", dev).CombinedOutput(); err != nil {
			return fmt.Errorf("diskutil unmountDisk %s: %s", dev, bytes.TrimSpace(out))
		}
		target = strings.Replace(dev, "/dev/disk", "/dev/rdisk", 1) // the raw node is far faster
		dd = []string{"dd", "of=" + target, "bs=4m"}
	} else {
		target = dev
		dd = []string{"dd", "of=" + target, "bs=4M", "conv=fsync", "status=progress"}
	}
	if os.Geteuid() != 0 {
		fmt.Fprintln(stdout, "sudo may ask for your password to write the disk.")
		dd = append([]string{"sudo"}, dd...)
	}
	cmd := exec.Command(dd[0], dd[1:]...)
	cmd.Stdin, cmd.Stdout, cmd.Stderr = r, stdout, os.Stderr
	err = cmd.Run()
	if werr := wait(); err == nil {
		err = werr
	}
	if err != nil {
		return fmt.Errorf("writing %s: %w", target, err)
	}
	if runtime.GOOS == "darwin" {
		exec.Command("diskutil", "eject", dev).Run()
	} else {
		exec.Command("sync").Run()
	}
	fmt.Fprintf(stdout, "done: %s is ready; remove it and boot the %s from it.\n", dev, map[string]string{image.BootRPi: "Raspberry Pi"}[im.Boot.Method]+map[bool]string{true: "PC", false: ""}[im.Boot.Method == image.BootUEFI])
	return nil
}

// checkDevice refuses anything that isn't a whole, removable disk, and the
// disks holding the system, the repo or Docker's data.
func checkDevice(root, dev string) (string, string, int64, error) {
	switch runtime.GOOS {
	case "darwin":
		return checkDeviceDarwin(root, dev)
	case "linux":
		return checkDeviceLinux(dev)
	}
	return "", "", 0, fmt.Errorf("kalpa flash doesn't support %s; use kalpa export and a flashing tool", runtime.GOOS)
}

func checkDeviceDarwin(root, dev string) (string, string, int64, error) {
	if !strings.HasPrefix(dev, "/dev/disk") {
		return "", "", 0, fmt.Errorf("%s: give a whole disk such as /dev/disk4 (see diskutil list external)", dev)
	}
	plist, err := exec.Command("diskutil", "info", "-plist", dev).Output()
	if err != nil {
		return "", "", 0, fmt.Errorf("%s: no such disk (see diskutil list external)", dev)
	}
	get := func(key string) string {
		c := exec.Command("plutil", "-extract", key, "raw", "-o", "-", "-")
		c.Stdin = bytes.NewReader(plist)
		out, _ := c.Output()
		return strings.TrimSpace(string(out))
	}
	if get("WholeDisk") != "true" || get("DeviceIdentifier") != get("ParentWholeDisk") {
		return "", "", 0, fmt.Errorf("%s is a partition; give the whole disk (%s)", dev, "/dev/"+get("ParentWholeDisk"))
	}
	if get("VirtualOrPhysical") == "Virtual" {
		return "", "", 0, fmt.Errorf("%s is a virtual disk (an APFS container or disk image)", dev)
	}
	removable := get("RemovableMedia") == "true" || get("Ejectable") == "true" || get("Internal") == "false"
	if !removable {
		return "", "", 0, fmt.Errorf("%s is an internal fixed disk; refusing", dev)
	}
	// Never the disk under the repo, Docker's data or the running system.
	for _, p := range []string{"/", root, filepath.Join(os.Getenv("HOME"), "Library/Containers/com.docker.docker"), dockerDataDir()} {
		if p == "" {
			continue
		}
		if real, err := filepath.EvalSymlinks(p); err == nil {
			p = real
		}
		if whole := wholeDiskOf(p); whole != "" && "/dev/"+whole == dev {
			return "", "", 0, fmt.Errorf("%s holds %s; refusing", dev, p)
		}
	}
	size, _ := strconv.ParseInt(get("TotalSize"), 10, 64)
	desc := fmt.Sprintf("%s, %.1f GB", strings.TrimSpace(get("MediaName")), float64(size)/1e9)
	return dev, desc, size, nil
}

// wholeDiskOf returns the physical whole disk (disk4) under a path, following
// APFS containers back to their physical store.
func wholeDiskOf(p string) string {
	out, err := exec.Command("df", p).Output()
	if err != nil {
		return ""
	}
	lines := strings.Split(strings.TrimSpace(string(out)), "\n")
	if len(lines) < 2 {
		return ""
	}
	devNode := strings.Fields(lines[len(lines)-1])[0]
	plist, err := exec.Command("diskutil", "info", "-plist", devNode).Output()
	if err != nil {
		return ""
	}
	get := func(key string) string {
		c := exec.Command("plutil", "-extract", key, "raw", "-o", "-", "-")
		c.Stdin = bytes.NewReader(plist)
		out, _ := c.Output()
		return strings.TrimSpace(string(out))
	}
	if store := get("APFSPhysicalStores.0.APFSPhysicalStore"); store != "" {
		plist2, err := exec.Command("diskutil", "info", "-plist", store).Output()
		if err == nil {
			plist = plist2
		}
	}
	return get("ParentWholeDisk")
}

// dockerDataDir is where Docker Desktop keeps its disk image, if it was moved.
func dockerDataDir() string {
	b, err := os.ReadFile(filepath.Join(os.Getenv("HOME"), "Library/Group Containers/group.com.docker/settings-store.json"))
	if err != nil {
		return ""
	}
	for _, k := range []string{`"DataFolder"`} {
		if i := bytes.Index(b, []byte(k)); i >= 0 {
			rest := b[i+len(k):]
			if a := bytes.IndexByte(rest, '"'); a >= 0 {
				if z := bytes.IndexByte(rest[a+1:], '"'); z >= 0 {
					return string(rest[a+1 : a+1+z])
				}
			}
		}
	}
	return ""
}

func checkDeviceLinux(dev string) (string, string, int64, error) {
	name := filepath.Base(dev)
	sys := "/sys/block/" + name
	if _, err := os.Stat(sys); err != nil {
		return "", "", 0, fmt.Errorf("%s is not a whole disk (see lsblk)", dev)
	}
	if b, _ := os.ReadFile(sys + "/removable"); strings.TrimSpace(string(b)) != "1" {
		// USB sticks often report 0; accept them when they hang off USB.
		link, _ := filepath.EvalSymlinks(sys)
		if !strings.Contains(link, "/usb") && !strings.HasPrefix(name, "mmcblk") {
			return "", "", 0, fmt.Errorf("%s is not removable (not USB or SD); refusing", dev)
		}
	}
	mounts, _ := os.ReadFile("/proc/mounts")
	for _, l := range strings.Split(string(mounts), "\n") {
		f := strings.Fields(l)
		if len(f) > 1 && strings.HasPrefix(f[0], dev) && (f[1] == "/" || f[1] == "/usr" || f[1] == "/home") {
			return "", "", 0, fmt.Errorf("%s holds %s; refusing", dev, f[1])
		}
	}
	b, _ := os.ReadFile(sys + "/size")
	sectors, _ := strconv.ParseInt(strings.TrimSpace(string(b)), 10, 64)
	model, _ := os.ReadFile(sys + "/device/model")
	return dev, fmt.Sprintf("%s, %.1f GB", strings.TrimSpace(string(model)), float64(sectors*512)/1e9), sectors * 512, nil
}

// exportTo copies a composed image (path relative to the output folder) to
// dst, leaving its runs of zeros as holes: a 5 GB image holds about 1 GB of
// data. On macOS a container copies it straight into dst's folder when Docker
// can see that folder, which is much faster than streaming it out.
func exportTo(root, rel, dst string) error {
	if needsBuilder() {
		if err := copyFromVolume(root, rel, dst); err == nil {
			return nil
		}
		os.Remove(dst)
	}
	r, size, wait, err := openComposed(root, rel)
	if err != nil {
		return err
	}
	defer r.Close()
	f, err := os.Create(dst)
	if err != nil {
		return err
	}
	n, err := sparseCopy(f, r)
	if err == nil {
		err = f.Truncate(n) // a hole at the end has no write to set the size
	}
	if cerr := f.Close(); err == nil {
		err = cerr
	}
	if werr := wait(); err == nil {
		err = werr
	}
	if err == nil && n != size {
		err = fmt.Errorf("copied %d of %d bytes", n, size)
	}
	return err
}

// copyFromVolume has a builder container cp the image into dst's folder,
// mounted from the Mac.
func copyFromVolume(root, rel, dst string) error {
	tag, err := builderImage(root, os.Stderr)
	if err != nil {
		return err
	}
	dir, err := filepath.Abs(filepath.Dir(dst))
	if err != nil {
		return err
	}
	cmd := exec.Command("docker", "run", "--rm", "-v", builderVolume+":/work:ro", "-v", dir+":/dst",
		tag, "cp", "--sparse=always", "/work/out/"+filepath.ToSlash(rel), "/dst/"+filepath.Base(dst))
	if out, err := cmd.CombinedOutput(); err != nil {
		return fmt.Errorf("%w: %s", err, strings.TrimSpace(string(out)))
	}
	return nil
}

// sparseCopy copies r to f, seeking over blocks of zeros instead of writing
// them. It returns the bytes read; the caller sets the file's final size.
func sparseCopy(f *os.File, r io.Reader) (int64, error) {
	buf := make([]byte, 1<<20)
	var n int64
	for {
		k, err := io.ReadFull(r, buf)
		if k > 0 {
			for off := 0; off < k; off += 64 << 10 {
				end := min(off+64<<10, k)
				blk := buf[off:end]
				if allZero(blk) {
					continue
				}
				if _, werr := f.WriteAt(blk, n+int64(off)); werr != nil {
					return n, werr
				}
			}
			n += int64(k)
		}
		if err == io.EOF || err == io.ErrUnexpectedEOF {
			return n, nil
		}
		if err != nil {
			return n, err
		}
	}
}

func allZero(b []byte) bool {
	for _, c := range b {
		if c != 0 {
			return false
		}
	}
	return true
}
