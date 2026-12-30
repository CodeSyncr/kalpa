// Package compose turns signed packages into a bootable disk image
// (docs/adr/0006-boot-and-layout.md, 0009-images.md).
//
// Layout (ADR-0011): a boot partition (ESP with systemd-boot + a UKI per slot,
// or the Raspberry Pi firmware partition), usr-a (read-only EROFS /usr) and
// usr-a-v (its dm-verity hash tree). On first boot the initrd's systemd-repart
// adds an empty slot B (usr-b, usr-b-v) and the btrfs root (/etc, /var, /home)
// in the rest of the disk. kalpad merges /etc with /usr/share/factory/etc.
package compose

import (
	"archive/tar"
	"bytes"
	"crypto/sha256"
	"debug/elf"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"os/exec"
	"path"
	"path/filepath"
	"sort"
	"strings"
	"time"

	"github.com/klauspost/compress/zstd"

	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/bootfmt"
	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/config"
	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/container"
	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/image"
	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/recipe"
	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/repo"
	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/sign"
)

// Options for one compose.
type Options struct {
	Image         *image.Image
	Set           *recipe.Set
	Config        *config.Config
	RepoRoot      string
	PkgDir        string // out/packages/<arch>
	OutDir        string // out/images/<name>
	WorkDir       string
	Verifier      *sign.Verifier
	RootPassword  string // development images only; empty = no root password set
	Version       string // IMAGE_VERSION; default: the newest package's epoch as YYYYMMDD.HHMMSS
	ReleaseKey    string // public release key, installed as /usr/lib/kalpa/keys/release.pub
	UpdateServer  string // written to /usr/lib/kalpa/update.conf with Channel
	Channel       string
	Extra         []string // packages added to the image's list (tests)
	SecureBootDir string   // db.key + db.crt: sign systemd-boot and UKIs (ADR-0012); skipped when absent
	Log           io.Writer

	signer *bootfmt.PESigner
	look   bootLook
}

// bootLook is how a package asks the boot to look (ADR-0019), from the files
// it puts in /usr/lib/kalpa/boot/. The desktop ships both.
type bootLook struct {
	// cmdline: kernel arguments for a boot with nothing but the logo on the
	// screen. Its presence also takes the screen off the console list (kernel
	// and systemd messages go to the serial port only) and hides the boot menu.
	cmdline []string
	// splash.bmp: the logo systemd-stub shows before the kernel starts.
	splash []byte
}

func (b bootLook) graphical() bool { return len(b.cmdline) > 0 }

func readBootLook(stage string) (bootLook, error) {
	var b bootLook
	dir := filepath.Join(stage, "usr/lib/kalpa/boot")
	if txt, err := os.ReadFile(filepath.Join(dir, "cmdline")); err == nil {
		for _, l := range strings.Split(string(txt), "\n") {
			if l, _, _ = strings.Cut(l, "#"); strings.TrimSpace(l) != "" {
				b.cmdline = append(b.cmdline, strings.Fields(l)...)
			}
		}
	} else if !os.IsNotExist(err) {
		return b, err
	}
	if bmp, err := os.ReadFile(filepath.Join(dir, "splash.bmp")); err == nil {
		if len(bmp) < 2 || bmp[0] != 'B' || bmp[1] != 'M' {
			return b, fmt.Errorf("/usr/lib/kalpa/boot/splash.bmp is not a BMP file")
		}
		b.splash = bmp
	} else if !os.IsNotExist(err) {
		return b, err
	}
	return b, nil
}

const (
	rootLabel = "kalpa-var"
	bootSize  = 512 * bootfmt.MiB
)

// Slots are the A/B system slots; the image ships A, first boot adds B.
var Slots = []string{"a", "b"}

func usrLabel(slot string) string    { return "kalpa-usr-" + slot }
func verityLabel(slot string) string { return "kalpa-usr-" + slot + "-v" }

// veritySize is the verity partition for a usr partition of usrSize bytes:
// the hash tree is 1/128 of the data plus its upper levels, so 1/64 leaves
// room (and at least 8 MiB).
func veritySize(usrSize int64) int64 {
	v := bootfmt.AlignUp(usrSize/64, bootfmt.MiB)
	if v < 8*bootfmt.MiB {
		v = 8 * bootfmt.MiB
	}
	return v
}

func (o *Options) logf(format string, a ...any) {
	if o.Log != nil {
		fmt.Fprintf(o.Log, format+"\n", a...)
	}
}

// Result describes a composed image.
type Result struct {
	Disk     string   `json:"disk"`
	SHA256   string   `json:"sha256"`
	Version  string   `json:"version"`
	RootHash string   `json:"root_hash"`
	Kernel   string   `json:"kernel"`
	Packages []string `json:"packages"`
	Cmdline  string   `json:"cmdline"`
	Epoch    int64    `json:"source_date_epoch"`
}

// Run composes the image.
func Run(o Options) (*Result, error) {
	im := o.Image
	start := time.Now()
	pkgs, err := o.resolve()
	if err != nil {
		return nil, err
	}
	o.logf("==> %s: %d packages", im.Name, len(pkgs))

	if err := os.RemoveAll(o.WorkDir); err != nil {
		return nil, err
	}
	stage := filepath.Join(o.WorkDir, "root")
	if err := os.MkdirAll(stage, 0o755); err != nil {
		return nil, err
	}
	var epoch int64
	var names []string
	if err := unpackAll(pkgs, stage); err != nil {
		return nil, err
	}
	for _, p := range pkgs {
		names = append(names, fmt.Sprintf("%s-%s-%d", p.Meta.Name, p.Meta.Version, p.Meta.Release))
		if p.Meta.SourceDateEpoch > epoch {
			epoch = p.Meta.SourceDateEpoch
		}
	}

	for _, file := range im.Containers {
		c, err := o.addContainer(file, stage)
		if err != nil {
			return nil, fmt.Errorf("%s: %w", file, err)
		}
		names = append(names, c)
	}

	if o.Version == "" {
		o.Version = time.Unix(epoch, 0).UTC().Format("20060102.150405")
	}
	kver, err := o.checkKernel(stage)
	if err != nil {
		return nil, err
	}
	if o.look, err = readBootLook(stage); err != nil {
		return nil, err
	}
	if o.look.graphical() {
		o.logf("    boot: logo only on screen (%s)", strings.Join(o.look.cmdline, " "))
	}
	usrSize := im.Rootfs.SizeMB * bootfmt.MiB
	if err := o.slotFiles(stage, usrSize); err != nil {
		return nil, err
	}
	if err := o.hermeticUsr(stage, kver, epoch); err != nil {
		return nil, err
	}
	// The build host's depmod looks in <base>/lib/modules; point it at /usr
	// for the run (the image itself has no /lib, systemd links it at boot).
	libLink := filepath.Join(stage, "lib")
	if err := os.Symlink("usr/lib", libLink); err != nil {
		return nil, err
	}
	err = run("depmod", "-b", stage, kver)
	os.Remove(libLink)
	if err != nil {
		return nil, err
	}

	if err := os.MkdirAll(o.OutDir, 0o755); err != nil {
		return nil, err
	}
	usrImg := filepath.Join(o.WorkDir, "usr.erofs")
	usrUUID := bootfmt.DerivedGUID(im.Name + " usr " + strings.Join(names, " ")).String()
	if err := setTimes(filepath.Join(stage, "usr"), epoch); err != nil {
		return nil, err
	}
	if err := run("mkfs.erofs", "-zlz4hc", "-T", fmt.Sprint(epoch), "--all-root", "-U", usrUUID, "-L", "kalpa-usr",
		usrImg, filepath.Join(stage, "usr")); err != nil {
		return nil, err
	}
	usrSum, err := repo.FileSHA256(usrImg)
	if err != nil {
		return nil, err
	}
	usrInfo, _ := os.Stat(usrImg)
	if usrInfo.Size() > usrSize {
		return nil, fmt.Errorf("/usr is %d MiB, more than rootfs.size_mb = %d", usrInfo.Size()/bootfmt.MiB, im.Rootfs.SizeMB)
	}
	if usrInfo.Size()%bootfmt.VerityBlock != 0 {
		return nil, fmt.Errorf("/usr image is %d bytes, not a multiple of %d", usrInfo.Size(), bootfmt.VerityBlock)
	}
	o.logf("    usr: %d MiB of %d (erofs, lz4hc)", usrInfo.Size()/bootfmt.MiB, im.Rootfs.SizeMB)

	// dm-verity: salt and UUID derive from the image, so composes reproduce.
	verityImg := filepath.Join(o.WorkDir, "usr.verity")
	saltSum := sha256.Sum256([]byte("kalpa verity salt " + im.Name + " " + usrSum))
	verity, err := bootfmt.FormatVerityFile(usrImg, verityImg, saltSum, bootfmt.DerivedGUID(im.Name+" verity "+usrSum))
	if err != nil {
		return nil, err
	}
	if verity.HashSize > veritySize(usrSize) {
		return nil, fmt.Errorf("verity tree is %d bytes, more than its %d-byte partition", verity.HashSize, veritySize(usrSize))
	}
	rootHash := hex.EncodeToString(verity.RootHash[:])
	o.logf("    verity: root hash %s", rootHash[:16])

	initrd, err := o.buildInitrd(stage, kver, epoch)
	if err != nil {
		return nil, err
	}
	o.logf("    initrd: %d MiB", len(initrd)/bootfmt.MiB)

	cmdline := o.cmdline("a", rootHash)
	bootImg := filepath.Join(o.WorkDir, "boot.img")
	parts := filepath.Join(o.OutDir, "parts")
	if err := os.RemoveAll(parts); err != nil {
		return nil, err
	}
	if err := os.MkdirAll(parts, 0o755); err != nil {
		return nil, err
	}
	var signer *bootfmt.PESigner
	if o.SecureBootDir != "" {
		if _, err := os.Stat(filepath.Join(o.SecureBootDir, "db.key")); err == nil {
			if signer, err = bootfmt.LoadPESigner(o.SecureBootDir); err != nil {
				return nil, err
			}
			o.logf("    secure boot: signing with db %s", bootfmt.CertFingerprint(filepath.Join(o.SecureBootDir, "db.crt")))
		}
	}
	o.signer = signer
	switch im.Boot.Method {
	case image.BootUEFI:
		ukis := map[string][]byte{}
		for _, slot := range Slots {
			if ukis[slot], err = o.buildUKI(stage, kver, initrd, o.cmdline(slot, rootHash)); err != nil {
				return nil, err
			}
			if signer != nil {
				if ukis[slot], err = signer.Sign(ukis[slot]); err != nil {
					return nil, fmt.Errorf("signing the slot %s UKI: %w", slot, err)
				}
			}
			if err := os.WriteFile(filepath.Join(parts, "kalpa-"+slot+".efi"), ukis[slot], 0o644); err != nil {
				return nil, err
			}
		}
		err = o.buildESP(stage, ukis["a"], bootImg, epoch)
	case image.BootRPi:
		err = o.buildPiBoot(stage, kver, initrd, cmdline, bootImg, epoch)
	}
	if err != nil {
		return nil, err
	}

	disk := filepath.Join(o.OutDir, im.Name+".raw")
	if err := o.writeDisk(disk, bootImg, usrImg, verityImg, usrSize, usrSum); err != nil {
		return nil, err
	}
	// What kalpa publish needs: the slot contents and the boot entries.
	if err := os.Rename(usrImg, filepath.Join(parts, "usr.erofs")); err != nil {
		return nil, err
	}
	if err := os.Rename(verityImg, filepath.Join(parts, "usr.verity")); err != nil {
		return nil, err
	}
	sum, err := repo.FileSHA256(disk)
	if err != nil {
		return nil, err
	}
	res := &Result{Disk: disk, SHA256: sum, Version: o.Version, RootHash: rootHash, Kernel: kver, Packages: names, Cmdline: redact(cmdline), Epoch: epoch}
	man, _ := json.MarshalIndent(res, "", "  ")
	if err := os.WriteFile(filepath.Join(o.OutDir, "manifest.json"), append(man, '\n'), 0o644); err != nil {
		return nil, err
	}
	o.logf("    %s (%s) in %s", filepath.Base(disk), sum[:16], time.Since(start).Round(time.Second))
	return res, nil
}

// addContainer makes a container from its lock file and unpacks it into /usr.
// It returns its name and version.
func (o *Options) addContainer(file, stage string) (string, error) {
	d, err := container.Load(filepath.Join(o.RepoRoot, file))
	if err != nil {
		return "", err
	}
	if d.Arch != o.Image.Arch {
		return "", fmt.Errorf("it is for %s, the image for %s", d.Arch, o.Image.Arch)
	}
	dst := filepath.Join(stage, "usr/lib", d.Name)
	if _, err := os.Lstat(dst); err == nil {
		return "", fmt.Errorf("a package already ships /usr/lib/%s", d.Name)
	}
	oci := filepath.Join(o.WorkDir, "container-"+d.Name)
	r, err := container.Run(container.Options{
		Def: d, PkgDir: o.PkgDir, WorkDir: oci + ".work", OutDir: oci, Verifier: o.Verifier, Log: o.Log,
	})
	if err != nil {
		return "", err
	}
	if err := container.Install(oci, dst); err != nil {
		return "", err
	}
	o.logf("    container: %s %s, %d MiB", d.Name, r.Version, r.Unpacked/bootfmt.MiB)
	return d.Name + "-" + r.Version, os.RemoveAll(oci)
}

func redact(cmdline string) string {
	var out []string
	for _, f := range strings.Fields(cmdline) {
		if strings.HasPrefix(f, "systemd.set_credential=passwd.") {
			f = "systemd.set_credential=passwd.hashed-password.root:<redacted>"
		}
		out = append(out, f)
	}
	return strings.Join(out, " ")
}

// resolve expands the image's package list, adds the kernel and runtime
// deps, drops compose.never, and opens (and verifies) every package. A
// dependency that isn't built and that no recipe here builds (a part kept in
// a private repository, such as Anuvad) is left out; anything the image
// itself lists must be built.
func (o *Options) resolve() ([]*repo.Package, error) {
	have := map[string]*repo.Package{}
	files, _ := filepath.Glob(filepath.Join(o.PkgDir, "*.kpk"))
	sort.Strings(files)
	for _, f := range files {
		p, err := repo.Open(f)
		if err != nil {
			return nil, err
		}
		if cur, ok := have[p.Meta.Name]; !ok || p.Meta.Newer(&cur.Meta) {
			have[p.Meta.Name] = p
		}
	}
	never := func(pkg string) bool {
		r, ok := o.Set.Provider(pkg)
		return ok && config.Matches(o.Config.Compose.Never, r)
	}
	var want []string
	for _, item := range append(append(append([]string{}, o.Image.Packages...), o.Extra...), o.Image.Kernel.Recipe) {
		g, isGroup := strings.CutPrefix(item, "@")
		if !isGroup {
			want = append(want, item)
			continue
		}
		if set, ok := o.Config.Sets[g]; ok {
			want = append(want, set...)
			continue
		}
		rs, err := o.Set.Select([]string{item})
		if err != nil {
			return nil, fmt.Errorf("%s: %w (define it under [sets] in kalpa.toml or as a recipes/ folder)", o.Image.File, err)
		}
		for _, r := range rs {
			want = append(want, r.Provides()...)
		}
	}
	picked := map[string]bool{}
	left := map[string]bool{}
	var visit func(pkg, from string, dep bool) error
	visit = func(pkg, from string, dep bool) error {
		if picked[pkg] || left[pkg] || never(pkg) {
			return nil
		}
		p, ok := have[pkg]
		if !ok {
			if _, buildable := o.Set.Provider(pkg); dep && !buildable {
				left[pkg] = true
				o.logf("    leaving out %s, which %s depends on: no recipe here builds it", pkg, from)
				return nil
			}
			return fmt.Errorf("%s needs package %q, which isn't built for %s (run kalpa build --arch %s %s)", from, pkg, o.Image.Arch, o.Image.Arch, pkg)
		}
		if err := p.Verify(o.Verifier); err != nil {
			return err
		}
		picked[pkg] = true
		for _, d := range p.Meta.Depends {
			if err := visit(d, pkg, true); err != nil {
				return err
			}
		}
		return nil
	}
	for _, w := range want {
		if err := visit(w, o.Image.Name, false); err != nil {
			return nil, err
		}
	}
	var out []*repo.Package
	for name := range picked {
		out = append(out, have[name])
	}
	sort.Slice(out, func(i, j int) bool { return out[i].Meta.Name < out[j].Meta.Name })
	return out, nil
}

// unpackAll extracts packages into stage, refusing two packages that ship
// the same file. Identical directories and symlinks are fine.
func unpackAll(pkgs []*repo.Package, stage string) error {
	type owner struct {
		pkg  string
		kind byte
		link string
	}
	seen := map[string]owner{}
	for _, p := range pkgs {
		hdrs, err := p.Headers()
		if err != nil {
			return err
		}
		for _, h := range hdrs {
			name := strings.TrimSuffix(h.Name, "/")
			cur := owner{p.Meta.Name, h.Typeflag, h.Linkname}
			if prev, ok := seen[name]; ok {
				same := prev.kind == cur.kind && (cur.kind == tar.TypeDir || (cur.kind == tar.TypeSymlink && prev.link == cur.link))
				if !same {
					return fmt.Errorf("%s is shipped by both %s and %s", name, prev.pkg, cur.pkg)
				}
				continue
			}
			seen[name] = cur
		}
		if err := p.Extract(stage); err != nil {
			return err
		}
	}
	return nil
}

// checkKernel finds the one kernel in the staged tree and checks it was
// built from the config fragments the image definition names.
func (o *Options) checkKernel(stage string) (string, error) {
	vm, _ := filepath.Glob(filepath.Join(stage, "usr/lib/modules/*/vmlinuz"))
	if len(vm) != 1 {
		return "", fmt.Errorf("expected exactly one kernel in usr/lib/modules, found %d", len(vm))
	}
	kver := filepath.Base(filepath.Dir(vm[0]))
	rec, err := os.ReadFile(filepath.Join(filepath.Dir(vm[0]), "kalpa-config-fragments"))
	if err != nil {
		return "", fmt.Errorf("kernel %s has no kalpa-config-fragments record: %w", kver, err)
	}
	var got []string
	for _, l := range strings.Split(strings.TrimSpace(string(rec)), "\n") {
		if f := strings.Fields(l); len(f) == 2 {
			got = append(got, f[1])
		}
	}
	if strings.Join(got, " ") != strings.Join(o.Image.Kernel.Config, " ") {
		return "", fmt.Errorf("kernel %s was built from %v, but %s asks for %v", kver, got, o.Image.File, o.Image.Kernel.Config)
	}
	return kver, nil
}

// hermeticUsr moves everything packages put outside /usr into
// /usr/share/factory (copied into place on first boot by systemd-tmpfiles),
// drops the merged-/usr symlinks systemd recreates itself, and writes
// /usr/lib/os-release.
func (o *Options) hermeticUsr(stage, kver string, epoch int64) error {
	factory := filepath.Join(stage, "usr/share/factory")
	_, err := os.Stat(filepath.Join(stage, "usr/bin/kalpad"))
	kalpad := err == nil
	var tmpfiles []string
	ents, err := os.ReadDir(stage)
	if err != nil {
		return err
	}
	for _, e := range ents {
		name := e.Name()
		full := filepath.Join(stage, name)
		switch {
		case name == "usr":
		case name == "etc" || name == "var":
			sub, err := os.ReadDir(full)
			if err != nil {
				return err
			}
			if err := os.MkdirAll(factory, 0o755); err != nil {
				return err
			}
			// systemd ships usr/share/factory/etc itself; package files in
			// /etc win over its generic copies.
			if err := mergeMove(full, filepath.Join(factory, name)); err != nil {
				return err
			}
			if name == "etc" && kalpad {
				continue // kalpad etc-merge installs /etc (ADR-0013)
			}
			for _, s := range sub {
				tmpfiles = append(tmpfiles, fmt.Sprintf("C /%s/%s - - - - -", name, s.Name()))
			}
		case name == "run":
			// /run is a tmpfs at boot; tmpfiles.d recreates package dirs.
			// Allow empty directories (dbus installs /run/dbus), nothing else.
			err := filepath.WalkDir(full, func(p string, d fs.DirEntry, err error) error {
				if err == nil && !d.IsDir() {
					err = fmt.Errorf("packages may not install files into /run; found /%s", strings.TrimPrefix(p, stage+"/"))
				}
				return err
			})
			if err != nil {
				return err
			}
			if err := os.RemoveAll(full); err != nil {
				return err
			}
		case e.Type()&fs.ModeSymlink != 0:
			t, _ := os.Readlink(full)
			if !strings.HasPrefix(t, "usr/") {
				return fmt.Errorf("top-level symlink /%s -> %s does not point into /usr", name, t)
			}
			os.Remove(full)
		default:
			return fmt.Errorf("packages may only install into /usr, /etc and /var; found /%s", name)
		}
	}
	if err := mergeSbin(stage); err != nil {
		return err
	}
	sort.Strings(tmpfiles)
	td := filepath.Join(stage, "usr/lib/tmpfiles.d")
	if err := os.MkdirAll(td, 0o755); err != nil {
		return err
	}
	body := "# Generated by kalpa compose: first-boot copies of package defaults.\n" + strings.Join(tmpfiles, "\n") + "\n"
	if err := os.WriteFile(filepath.Join(td, "00-kalpa-factory.conf"), []byte(body), 0o644); err != nil {
		return err
	}
	return os.WriteFile(filepath.Join(stage, "usr/lib/os-release"), []byte(o.osRelease(epoch)), 0o644)
}

// mergeSbin folds /usr/sbin into /usr/bin and leaves usr/sbin -> bin, so
// one PATH entry finds every command (ADR-0006).
func mergeSbin(stage string) error {
	sbin := filepath.Join(stage, "usr/sbin")
	fi, err := os.Lstat(sbin)
	if os.IsNotExist(err) || (err == nil && fi.Mode()&fs.ModeSymlink != 0) {
		return nil
	}
	if err != nil {
		return err
	}
	ents, err := os.ReadDir(sbin)
	if err != nil {
		return err
	}
	for _, e := range ents {
		dst := filepath.Join(stage, "usr/bin", e.Name())
		if _, err := os.Lstat(dst); err == nil {
			return fmt.Errorf("both /usr/bin and /usr/sbin have %s", e.Name())
		}
		if err := os.Rename(filepath.Join(sbin, e.Name()), dst); err != nil {
			return err
		}
	}
	if err := os.Remove(sbin); err != nil {
		return err
	}
	return os.Symlink("bin", sbin)
}

// mergeMove moves src to dst; when dst is an existing directory, src's
// entries are merged into it, replacing files of the same name.
func mergeMove(src, dst string) error {
	di, err := os.Lstat(dst)
	if os.IsNotExist(err) {
		return os.Rename(src, dst)
	}
	if err != nil {
		return err
	}
	si, err := os.Lstat(src)
	if err != nil {
		return err
	}
	if !si.IsDir() || !di.IsDir() {
		if err := os.RemoveAll(dst); err != nil {
			return err
		}
		return os.Rename(src, dst)
	}
	ents, err := os.ReadDir(src)
	if err != nil {
		return err
	}
	for _, e := range ents {
		if err := mergeMove(filepath.Join(src, e.Name()), filepath.Join(dst, e.Name())); err != nil {
			return err
		}
	}
	return os.Remove(src)
}

// osRelease: IMAGE_VERSION sorts as a version (systemd-boot boots the newest
// entry first), VERSION_ID is the release date.
func (o *Options) osRelease(epoch int64) string {
	ver := time.Unix(epoch, 0).UTC().Format("2006.01.02")
	return fmt.Sprintf(`NAME="Kalpa OS"
PRETTY_NAME="Kalpa OS (development %s)"
ID=kalpa
VERSION_ID=%s
IMAGE_ID=%s
IMAGE_VERSION=%s
HOME_URL="https://kalpa.dev"
ANSI_COLOR="38;2;47;107;79"
`, o.Version, ver, o.Image.Name, o.Version)
}

// cmdline boots slot from its verity-checked /usr (ADR-0011).
func (o *Options) cmdline(slot, rootHash string) string {
	c := []string{
		"usrhash=" + rootHash,
		"systemd.verity_usr_data=PARTLABEL=" + usrLabel(slot),
		"systemd.verity_usr_hash=PARTLABEL=" + verityLabel(slot),
		"mount.usr=/dev/mapper/usr", "mount.usrfstype=erofs", "mount.usrflags=ro",
		"root=PARTLABEL=" + rootLabel, "rootfstype=btrfs", "rootflags=compress=zstd:1", "rw",
		// On first boot the root partition appears only after systemd-repart
		// creates it, which waits for /usr: allow slow USB sticks and SD cards.
		"systemd.default_device_timeout_sec=300",
		// Our layout is explicit (partition labels), not discovered: gpt-auto
		// would look for /usr by a root-hash-derived UUID, which slots don't use.
		"systemd.gpt_auto=0",
	}
	serial, screen := "console=ttyS0,115200", "console=tty0"
	switch {
	case o.Image.Boot.Method == image.BootRPi:
		serial, screen = "console=serial0,115200", "console=tty1"
	case o.Image.Arch == "aarch64":
		serial = "console=ttyAMA0,115200"
	}
	// The last console= is /dev/console (systemd's status output and its
	// first-boot questions): the screen. The serial port still gets kernel
	// messages and a login prompt. A graphical boot keeps text off the
	// screen: everything goes to the serial port (ADR-0019).
	if o.look.graphical() {
		c = append(c, serial)
		c = append(c, o.look.cmdline...)
	} else {
		c = append(c, serial, screen)
	}
	if o.RootPassword != "" {
		c = append(c, "systemd.set_credential=passwd.hashed-password.root:"+o.RootPassword)
	}
	return strings.Join(c, " ")
}

// initrdKeep reports whether a /usr path from the staged root goes into the initrd.
func initrdKeep(rel string) bool {
	keepDirs := []string{"usr/lib/systemd/", "usr/lib/udev/", "usr/lib/repart.d/", "usr/lib/sysusers.d/", "usr/lib/modprobe.d/"}
	dropDirs := []string{"usr/lib/systemd/boot/", "usr/lib/systemd/user/", "usr/lib/systemd/user-generators/", "usr/lib/systemd/catalog/", "usr/lib/systemd/ukify"}
	for _, d := range dropDirs {
		if strings.HasPrefix(rel, d) {
			return false
		}
	}
	for _, d := range keepDirs {
		if strings.HasPrefix(rel, d) {
			return true
		}
	}
	base := path.Base(rel)
	if strings.HasPrefix(rel, "usr/bin/") || strings.HasPrefix(rel, "usr/sbin/") {
		switch {
		case strings.HasPrefix(base, "systemd-"), strings.HasPrefix(base, "mkfs."), strings.HasPrefix(base, "fsck"):
			return true
		}
		switch base {
		case "bash", "sh", "systemctl", "udevadm", "journalctl", "mount", "umount", "sulogin", "blkid",
			"btrfs", "kmod", "modprobe", "insmod", "rmmod", "lsmod", "ls", "cat", "mkdir", "ln", "rm", "cp",
			"echo", "sleep", "true", "false", "uname", "dmesg", "less", "loadkeys", "setfont", "e2fsck", "ldconfig",
			"kalpad", "veritysetup", "dmsetup":
			return true
		}
	}
	// Libraries systemd opens at run time (dlopen) rather than linking.
	for _, l := range []string{"libkmod.so", "liblzma.so", "libzstd.so", "liblz4.so", "libcrypt.so", "libblkid.so", "libmount.so", "libfdisk.so", "libcryptsetup.so"} {
		if strings.HasPrefix(rel, "usr/lib/"+l) {
			return true
		}
	}
	return false
}

// buildInitrd copies what systemd needs to boot into a cpio, plus every
// shared library those binaries link against (found from their ELF headers).
func (o *Options) buildInitrd(stage, kver string, epoch int64) ([]byte, error) {
	dir := filepath.Join(o.WorkDir, "initrd")
	var paths []string
	err := filepath.WalkDir(filepath.Join(stage, "usr"), func(p string, d fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		rel, _ := filepath.Rel(stage, p)
		rel = filepath.ToSlash(rel)
		if !d.IsDir() && initrdKeep(rel) {
			paths = append(paths, rel)
		}
		return nil
	})
	if err != nil {
		return nil, err
	}
	// Library closure.
	libs := map[string]bool{}
	queue := append([]string{}, paths...)
	for len(queue) > 0 {
		rel := queue[0]
		queue = queue[1:]
		for _, need := range elfNeeds(filepath.Join(stage, rel)) {
			lib := "usr/lib/" + need
			if libs[lib] {
				continue
			}
			if _, err := os.Lstat(filepath.Join(stage, lib)); err != nil {
				continue // the loader itself, or a library outside /usr/lib
			}
			libs[lib] = true
			queue = append(queue, lib)
			// Follow symlinks to the real file too.
			if t, err := filepath.EvalSymlinks(filepath.Join(stage, lib)); err == nil {
				r, _ := filepath.Rel(stage, t)
				r = filepath.ToSlash(r)
				if !libs[r] {
					libs[r] = true
					queue = append(queue, r)
				}
			}
		}
	}
	loaders, _ := filepath.Glob(filepath.Join(stage, "usr/lib/ld-linux*"))
	for _, l := range loaders {
		r, _ := filepath.Rel(stage, l)
		libs[filepath.ToSlash(r)] = true
		if t, err := filepath.EvalSymlinks(l); err == nil {
			r, _ := filepath.Rel(stage, t)
			libs[filepath.ToSlash(r)] = true
		}
	}
	for l := range libs {
		paths = append(paths, l)
	}
	set := map[string]bool{}
	for _, p := range paths {
		if set[p] {
			continue
		}
		set[p] = true
		if err := copyEntry(stage, dir, p); err != nil {
			return nil, err
		}
	}
	// Skeleton: merged-/usr links, mount points, and the files systemd checks.
	for _, d := range []string{"dev", "proc", "sys", "run", "tmp", "sysroot", "etc", "root", "var"} {
		os.MkdirAll(filepath.Join(dir, d), 0o755)
	}
	for l, t := range map[string]string{"bin": "usr/bin", "sbin": "usr/bin", "usr/sbin": "bin", "lib": "usr/lib", "lib64": "usr/lib", "init": "usr/lib/systemd/systemd"} {
		if err := os.Symlink(t, filepath.Join(dir, l)); err != nil {
			return nil, err
		}
	}
	rel := strings.Replace(o.osRelease(epoch), `PRETTY_NAME="Kalpa OS (development)"`, `PRETTY_NAME="Kalpa OS initrd"`, 1)
	etc := map[string]string{
		"etc/initrd-release": rel,
		"etc/passwd":         "root:x:0:0:root:/root:/bin/bash\nnobody:x:65534:65534:Nobody:/:/usr/bin/false\n",
		"etc/group":          initrdGroups,
		"etc/nsswitch.conf":  "passwd: files\ngroup: files\nshadow: files\n",
	}
	for p, body := range etc {
		if err := os.WriteFile(filepath.Join(dir, p), []byte(body), 0o644); err != nil {
			return nil, err
		}
	}
	os.Symlink("initrd-release", filepath.Join(dir, "etc/os-release"))
	all, err := repo.Collect(dir)
	if err != nil {
		return nil, err
	}
	if err := setTimes(dir, epoch); err != nil {
		return nil, err
	}
	var buf bytes.Buffer
	enc, err := zstd.NewWriter(&buf, zstd.WithEncoderLevel(zstd.SpeedBetterCompression), zstd.WithEncoderConcurrency(1))
	if err != nil {
		return nil, err
	}
	if err := bootfmt.WriteCpio(enc, dir, all, epoch); err != nil {
		return nil, err
	}
	if err := enc.Close(); err != nil {
		return nil, err
	}
	return buf.Bytes(), nil
}

// Groups udev rules and systemd refer to in the initrd.
const initrdGroups = `root:x:0:
tty:x:5:
disk:x:6:
kmem:x:9:
wheel:x:10:
cdrom:x:11:
dialout:x:18:
floppy:x:19:
tape:x:33:
audio:x:63:
video:x:39:
utmp:x:22:
input:x:97:
kvm:x:61:
render:x:98:
sgx:x:99:
lp:x:7:
adm:x:4:
systemd-journal:x:190:
clock:x:96:
nogroup:x:65534:
`

func elfNeeds(file string) []string {
	f, err := elf.Open(file)
	if err != nil {
		return nil
	}
	defer f.Close()
	libs, _ := f.ImportedLibraries()
	return libs
}

func copyEntry(srcRoot, dstRoot, rel string) error {
	src := filepath.Join(srcRoot, rel)
	dst := filepath.Join(dstRoot, rel)
	if err := os.MkdirAll(filepath.Dir(dst), 0o755); err != nil {
		return err
	}
	fi, err := os.Lstat(src)
	if err != nil {
		return err
	}
	if fi.Mode()&fs.ModeSymlink != 0 {
		t, err := os.Readlink(src)
		if err != nil {
			return err
		}
		return os.Symlink(t, dst)
	}
	b, err := os.ReadFile(src)
	if err != nil {
		return err
	}
	return os.WriteFile(dst, b, fi.Mode().Perm())
}

// buildUKI makes the unified kernel image that boots one slot.
func (o *Options) buildUKI(stage, kver string, initrd []byte, cmdline string) ([]byte, error) {
	efiArch := map[string]string{"x86_64": "x64", "aarch64": "aa64"}[o.Image.Arch]
	stub, err := os.ReadFile(filepath.Join(stage, "usr/lib/systemd/boot/efi/linux"+efiArch+".efi.stub"))
	if err != nil {
		return nil, fmt.Errorf("systemd-stub: %w", err)
	}
	kernel, err := os.ReadFile(filepath.Join(stage, "usr/lib/modules", kver, "vmlinuz"))
	if err != nil {
		return nil, err
	}
	osrel, err := os.ReadFile(filepath.Join(stage, "usr/lib/os-release"))
	if err != nil {
		return nil, err
	}
	sections := []bootfmt.UKISection{
		{Name: ".osrel", Data: osrel},
		{Name: ".cmdline", Data: []byte(cmdline + "\x00")},
	}
	if o.look.splash != nil {
		sections = append(sections, bootfmt.UKISection{Name: ".splash", Data: o.look.splash})
	}
	return bootfmt.BuildUKI(stub, append(sections, []bootfmt.UKISection{
		{Name: ".uname", Data: []byte(kver)},
		{Name: ".initrd", Data: initrd},
		{Name: ".linux", Data: kernel},
	}...))
}

// buildESP lays out the EFI system partition with slot A's entry. Entries are
// kalpa-<slot>.efi; kalpad adds the other slot's as kalpa-<slot>+3.efi, and
// systemd-boot counts its tries (ADR-0011).
func (o *Options) buildESP(stage string, uki []byte, out string, epoch int64) error {
	efiArch := map[string]string{"x86_64": "x64", "aarch64": "aa64"}[o.Image.Arch]
	efiBoot := map[string]string{"x86_64": "BOOTX64.EFI", "aarch64": "BOOTAA64.EFI"}[o.Image.Arch]
	sdboot, err := os.ReadFile(filepath.Join(stage, "usr/lib/systemd/boot/efi/systemd-boot"+efiArch+".efi"))
	if err != nil {
		return fmt.Errorf("systemd-boot: %w", err)
	}
	if o.signer != nil {
		if sdboot, err = o.signer.Sign(sdboot); err != nil {
			return fmt.Errorf("signing systemd-boot: %w", err)
		}
	}
	tree := filepath.Join(o.WorkDir, "esp")
	// A graphical boot hides the menu; holding a key at power-on shows it.
	menuTimeout := "2"
	if o.look.graphical() {
		menuTimeout = "menu-hidden"
	}
	files := map[string][]byte{
		"EFI/BOOT/" + efiBoot:                         sdboot,
		"EFI/systemd/systemd-boot" + efiArch + ".efi": sdboot,
		"EFI/Linux/kalpa-a.efi":                       uki,
		// No menu editor: the command line pins the verity root hash.
		"loader/loader.conf": []byte("timeout " + menuTimeout + "\neditor no\nconsole-mode keep\nauto-entries no\nauto-firmware no\n"),
	}
	if err := writeTree(tree, files, epoch); err != nil {
		return err
	}
	return fatImage(out, tree, "KALPA-ESP", o.Image.Name)
}

func (o *Options) buildPiBoot(stage, kver string, initrd []byte, cmdline, out string, epoch int64) error {
	mod := filepath.Join(stage, "usr/lib/modules", kver)
	kernel, err := os.ReadFile(filepath.Join(mod, "vmlinuz"))
	if err != nil {
		return err
	}
	files := map[string][]byte{
		"kernel_2712.img": kernel,
		"initrd.img":      initrd,
		"cmdline.txt":     []byte(cmdline + "\n"),
		"config.txt": []byte(`# Kalpa OS: Raspberry Pi 5
arm_64bit=1
kernel=kernel_2712.img
initramfs initrd.img followkernel
enable_uart=1
disable_overscan=1
dtparam=pciex1
`),
	}
	dtbs, _ := filepath.Glob(filepath.Join(mod, "dtb/broadcom/bcm2712*.dtb"))
	if len(dtbs) == 0 {
		return fmt.Errorf("kernel %s has no bcm2712 device trees in %s/dtb/broadcom", kver, mod)
	}
	for _, d := range dtbs {
		b, err := os.ReadFile(d)
		if err != nil {
			return err
		}
		files[filepath.Base(d)] = b
	}
	ovl, _ := filepath.Glob(filepath.Join(mod, "dtb/overlays/*"))
	for _, d := range ovl {
		b, err := os.ReadFile(d)
		if err != nil {
			return err
		}
		files["overlays/"+filepath.Base(d)] = b
	}
	tree := filepath.Join(o.WorkDir, "piboot")
	if err := writeTree(tree, files, epoch); err != nil {
		return err
	}
	return fatImage(out, tree, "KALPA-BOOT", o.Image.Name)
}

func writeTree(root string, files map[string][]byte, epoch int64) error {
	for p, b := range files {
		full := filepath.Join(root, filepath.FromSlash(p))
		if err := os.MkdirAll(filepath.Dir(full), 0o755); err != nil {
			return err
		}
		if err := os.WriteFile(full, b, 0o644); err != nil {
			return err
		}
	}
	return setTimes(root, epoch)
}

// fatImage makes a FAT32 image of bootSize holding tree, with a volume ID
// derived from seed and fixed timestamps.
func fatImage(out, tree, label, seed string) error {
	os.Remove(out)
	id := bootfmt.DerivedGUID(seed + " fat")
	vol := hex.EncodeToString(id[:4])
	if err := run("mkfs.vfat", "-F", "32", "-n", label, "-i", vol, "--invariant", "-C", out, fmt.Sprint(bootSize/1024)); err != nil {
		return err
	}
	ents, err := os.ReadDir(tree)
	if err != nil {
		return err
	}
	args := []string{"-s", "-m", "-i", out}
	for _, e := range ents {
		args = append(args, filepath.Join(tree, e.Name()))
	}
	args = append(args, "::")
	cmd := exec.Command("mcopy", args...)
	cmd.Env = append(os.Environ(), "MTOOLS_SKIP_CHECK=1", "TZ=UTC")
	if out, err := cmd.CombinedOutput(); err != nil {
		return fmt.Errorf("mcopy: %v: %s", err, out)
	}
	return nil
}

func (o *Options) writeDisk(disk, bootImg, usrImg, verityImg string, usrSize int64, usrSum string) error {
	usrType := map[string]string{"x86_64": bootfmt.TypeUsrX86_64, "aarch64": bootfmt.TypeUsrArm64}[o.Image.Arch]
	verType := map[string]string{"x86_64": bootfmt.TypeUsrVerityX86_64, "aarch64": bootfmt.TypeUsrVerityArm64}[o.Image.Arch]
	bootStart := int64(bootfmt.MiB)
	usrStart := bootStart + bootSize
	verStart := usrStart + usrSize
	verSize := veritySize(usrSize)
	size := verStart + verSize + bootfmt.MiB // room for the backup GPT
	verF, err := os.Open(verityImg)
	if err != nil {
		return err
	}
	defer verF.Close()
	bootF, err := os.Open(bootImg)
	if err != nil {
		return err
	}
	defer bootF.Close()
	usrF, err := os.Open(usrImg)
	if err != nil {
		return err
	}
	defer usrF.Close()
	bootLabel := "ESP"
	if o.Image.Boot.Method == image.BootRPi {
		bootLabel = "KALPA-BOOT"
	}
	parts := []bootfmt.Partition{
		{Type: bootfmt.TypeESP, ID: bootfmt.DerivedGUID(o.Image.Name + " boot " + usrSum), Label: bootLabel, Start: bootStart, Size: bootSize, Data: bootF},
		{Type: usrType, ID: bootfmt.DerivedGUID(o.Image.Name + " usr-a " + usrSum), Label: usrLabel("a"), Start: usrStart, Size: usrSize, Data: usrF},
		{Type: verType, ID: bootfmt.DerivedGUID(o.Image.Name + " usr-a-v " + usrSum), Label: verityLabel("a"), Start: verStart, Size: verSize, Data: verF},
	}
	tmp := disk + ".tmp"
	f, err := os.Create(tmp)
	if err != nil {
		return err
	}
	if err := f.Truncate(size); err != nil {
		f.Close()
		return err
	}
	if err := bootfmt.WriteGPT(f, size, bootfmt.DerivedGUID(o.Image.Name+" disk "+usrSum), parts); err != nil {
		f.Close()
		return err
	}
	if err := f.Close(); err != nil {
		return err
	}
	return os.Rename(tmp, disk)
}

func setTimes(root string, epoch int64) error {
	t := time.Unix(epoch, 0)
	var dirs []string
	err := filepath.WalkDir(root, func(p string, d fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if d.Type()&fs.ModeSymlink != 0 {
			return nil
		}
		if d.IsDir() {
			dirs = append(dirs, p)
			return nil
		}
		return os.Chtimes(p, t, t)
	})
	if err != nil {
		return err
	}
	for i := len(dirs) - 1; i >= 0; i-- {
		if err := os.Chtimes(dirs[i], t, t); err != nil {
			return err
		}
	}
	return nil
}

func run(name string, args ...string) error {
	cmd := exec.Command(name, args...)
	var out bytes.Buffer
	cmd.Stdout, cmd.Stderr = &out, &out
	if err := cmd.Run(); err != nil {
		var ee *exec.Error
		if errors.As(err, &ee) {
			return fmt.Errorf("%s not found: compose runs in the build container (kalpa compose on macOS does that)", name)
		}
		return fmt.Errorf("%s %s: %v\n%s", name, strings.Join(args, " "), err, out.String())
	}
	return nil
}

// HashPassword makes a SHA-512 crypt hash with a salt derived from the image
// name, using the build container's openssl.
func HashPassword(pw, seed string) (string, error) {
	sum := sha256.Sum256([]byte("kalpa salt " + seed))
	salt := hex.EncodeToString(sum[:8])
	out, err := exec.Command("openssl", "passwd", "-6", "-salt", salt, pw).Output()
	if err != nil {
		return "", fmt.Errorf("openssl passwd: %w", err)
	}
	return strings.TrimSpace(string(out)), nil
}

// slotFiles writes what the A/B layout needs inside /usr: systemd-repart
// definitions that add slot B and the root on first boot (existing partitions
// are matched in order by type, so A is listed first), the release key and
// the update channel.
func (o *Options) slotFiles(stage string, usrSize int64) error {
	vs := veritySize(usrSize)
	files := map[string]string{
		// Existing partitions keep their size (without a maximum, repart
		// would grow them into the free space).
		"usr/lib/repart.d/00-esp.conf":     fmt.Sprintf("[Partition]\nType=esp\nSizeMinBytes=%d\nSizeMaxBytes=%d\n", int64(bootSize), int64(bootSize)),
		"usr/lib/repart.d/01-usr-a.conf":   fmt.Sprintf("[Partition]\nType=usr\nLabel=%s\nSizeMinBytes=%d\nSizeMaxBytes=%d\n", usrLabel("a"), usrSize, usrSize),
		"usr/lib/repart.d/02-usr-a-v.conf": fmt.Sprintf("[Partition]\nType=usr-verity\nLabel=%s\nSizeMinBytes=%d\nSizeMaxBytes=%d\n", verityLabel("a"), vs, vs),
		"usr/lib/repart.d/10-usr-b.conf":   fmt.Sprintf("# Slot B, empty until the first update (ADR-0011).\n[Partition]\nType=usr\nLabel=%s\nSizeMinBytes=%d\nSizeMaxBytes=%d\n", usrLabel("b"), usrSize, usrSize),
		"usr/lib/repart.d/11-usr-b-v.conf": fmt.Sprintf("[Partition]\nType=usr-verity\nLabel=%s\nSizeMinBytes=%d\nSizeMaxBytes=%d\n", verityLabel("b"), vs, vs),
	}
	if o.ReleaseKey != "" {
		b, err := os.ReadFile(o.ReleaseKey)
		if err != nil {
			return fmt.Errorf("release key: %w", err)
		}
		files["usr/lib/kalpa/keys/release.pub"] = string(b)
	}
	if o.UpdateServer != "" {
		ch := o.Channel
		if ch == "" {
			ch = "stable"
		}
		files["usr/lib/kalpa/update.conf"] = fmt.Sprintf("# Set by kalpa compose; override in /etc/kalpa/update.conf.\nserver = %s\nchannel = %s\n", o.UpdateServer, ch)
	}
	for p, body := range files {
		full := filepath.Join(stage, p)
		if err := os.MkdirAll(filepath.Dir(full), 0o755); err != nil {
			return err
		}
		if err := os.WriteFile(full, []byte(body), 0o644); err != nil {
			return err
		}
	}
	return nil
}
