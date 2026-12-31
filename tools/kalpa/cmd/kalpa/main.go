// Command kalpa is Kalpa OS's build tool.
package main

import (
	"context"
	"errors"
	"flag"
	"fmt"
	"io"
	"os"
	"os/exec"
	"os/signal"
	"path/filepath"
	"runtime"
	"sort"
	"strings"

	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/bootfmt"
	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/build"
	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/compose"
	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/config"
	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/image"
	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/recipe"
	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/repo"
	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/sandbox"
	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/sign"
	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/source"
)

const usage = `kalpa — the Kalpa OS build tool

Usage:
  kalpa check [target...]           validate recipes and the dependency graph
  kalpa graph [target...]           print the dependency graph (Graphviz DOT)
  kalpa build [flags] target...     build recipes into signed .kpk packages
  kalpa repo index [--arch A]       write a signed index.json for built packages
  kalpa verify file.kpk...          check a package's signature and show it
  kalpa unpack DIR pkg...           verify packages (names or files) and unpack them into DIR
  kalpa keygen [--out keys/name]    create a signing key pair
  kalpa compose IMAGE               build a bootable disk image from packages
  kalpa container [--update] FILE   make an OCI image from pinned packages (--update: pin the newest first)
  kalpa qemu IMAGE [--test]         boot a composed image in QEMU (serial console)
                  --vnc           the PC as a virtual machine you use through vnc://localhost:5900
                  --native        on a Mac: the aarch64 image on the Mac's own CPU, in a window
                  --headless      with --native: no window; screendumps and input through the monitor/QMP sockets
                  --screen WxH    with --native: the virtual screen's size (default 1680x1050)
                  --fullscreen    with --native: the Mac window starts full screen
  kalpa publish IMAGE [--channel C] make a composed image the channel's latest update
  kalpa publish-code [--app]        sign Kalpa Code's extension library, and with --app the app, for its server
  kalpa reports [ID]               what devices report is wrong with them, the most common first
  kalpa gate2 IMAGE [--secure-boot] run the Phase 2 gate (updates, rollback, power cut, tampering) in QEMU
  kalpa gate3 IMAGE [--venus]       run the Phase 3 gate (kmscube, vkcube, audio, Bluetooth, Devanagari) in QEMU
  kalpa gate4 IMAGE [--no-compose]  run the Phase 4 gate (session, apps at 150%, window management, hotplug, suspend);
                                    on a Mac, QEMU runs on the Mac's own CPU
  kalpa passkeytest IMAGE           Kalpa Browser's passkeys end to end in QEMU (a test site, the sheets typed into)
  kalpa flash IMAGE DEVICE          write a composed image to a USB stick or SD card
  kalpa export IMAGE FILE           copy a composed image out (for Raspberry Pi Imager, Etcher, UTM)
  kalpa shell [cmd...]              open a shell (or run cmd) in the build environment

On macOS, build and shell run inside the Docker build container (docs/adr/0002-build-host.md).

A target is a recipe name or @group (any folder under recipes/).
With no target, check and graph use every recipe.
An IMAGE is pc, rpi5, aarch64 (QEMU/UTM) or a path such as images/pc.toml.

Environment:
  KALPA_ROOT   repo root (default: found by walking up from the current directory)
  KALPA_KEY    signing key (default: keys/kalpa-dev.key)
  KALPA_CACHE  source cache (default: .cache/sources)
  KALPA_CARGO_HOME  crates shared by cargo builds (default: cargo-home next to the source cache)
  KALPA_OUT    packages and work trees (default: out)
`

func main() {
	if err := run(os.Args[1:], os.Stdout, os.Stderr); err != nil {
		var exit *exec.ExitError
		if errors.As(err, &exit) {
			os.Exit(exit.ExitCode()) // the build container already printed why
		}
		fmt.Fprintln(os.Stderr, "kalpa:", err)
		os.Exit(1)
	}
}

// extraCommands are commands that files kept outside this repository add
// when they're in the checkout (Anuvad's, from its private repository), each
// with its line for the help.
var (
	extraCommands = map[string]func(args []string, stdout, stderr io.Writer) error{}
	extraUsage    []string
)

func run(args []string, stdout, stderr io.Writer) error {
	if len(args) == 0 || args[0] == "-h" || args[0] == "--help" || args[0] == "help" {
		fmt.Fprint(stdout, usage)
		if len(extraUsage) > 0 {
			fmt.Fprintf(stdout, "\nIn this checkout, also:\n%s\n", strings.Join(extraUsage, "\n"))
		}
		return nil
	}
	cmd, rest := args[0], args[1:]
	native := false
	for _, a := range rest {
		native = native || a == "--native" || a == "-native"
	}
	if (cmd == "build" || cmd == "shell" || cmd == "compose" || cmd == "container" || cmd == "publish" || cmd == "gate2" || cmd == "gate3" || (cmd == "qemu" && !native)) && needsBuilder() {
		return inBuilder(args, stderr)
	}
	switch cmd {
	case "shell":
		if len(rest) == 0 {
			rest = []string{"bash"}
		}
		c := exec.Command(rest[0], rest[1:]...)
		c.Stdin, c.Stdout, c.Stderr = os.Stdin, stdout, stderr
		return c.Run()
	case "check":
		return cmdCheck(rest, stdout, stderr)
	case "graph":
		return cmdGraph(rest, stdout, stderr)
	case "build":
		return cmdBuild(rest, stdout, stderr)
	case "repo":
		if len(rest) == 0 || rest[0] != "index" {
			return errors.New("usage: kalpa repo index [--arch A]")
		}
		return cmdRepoIndex(rest[1:], stdout)
	case "verify":
		return cmdVerify(rest, stdout)
	case "keygen":
		return cmdKeygen(rest, stdout)
	case "unpack":
		return cmdUnpack(rest, stdout)
	case "compose":
		return cmdCompose(rest, stdout, stderr)
	case "container":
		return cmdContainer(rest, stdout, stderr)
	case "qemu":
		return cmdQemu(rest, stdout, stderr)
	case "publish":
		return cmdPublish(rest, stdout, stderr)
	case "publish-code":
		return cmdPublishCode(rest, stdout, stderr)
	case "reports":
		return cmdReports(rest, stdout, stderr)
	case "gate2":
		return cmdGate2(rest, stdout, stderr)
	case "gate3":
		return cmdGate3(rest, stdout, stderr)
	case "gate4":
		return cmdGate4(rest, stdout, stderr)
	case "passkeytest":
		return cmdPasskeyTest(rest, stdout, stderr)
	case "flash":
		return cmdFlash(rest, stdout)
	case "export":
		return cmdExport(rest, stdout)
	default:
		if f, ok := extraCommands[cmd]; ok {
			return f(rest, stdout, stderr)
		}
		return fmt.Errorf("unknown command %q (run kalpa --help)", cmd)
	}
}

// parse lets flags appear before or after positional arguments.
func parse(fs *flag.FlagSet, args []string) ([]string, error) {
	var pos []string
	for {
		if err := fs.Parse(args); err != nil {
			return nil, err
		}
		args = fs.Args()
		if len(args) == 0 {
			return pos, nil
		}
		if args[0] == "--" {
			return append(pos, args[1:]...), nil
		}
		pos = append(pos, args[0])
		args = args[1:]
	}
}

func repoRoot() (string, error) {
	if r := os.Getenv("KALPA_ROOT"); r != "" {
		return filepath.Abs(r)
	}
	dir, err := os.Getwd()
	if err != nil {
		return "", err
	}
	for {
		if fi, err := os.Stat(filepath.Join(dir, "recipes")); err == nil && fi.IsDir() {
			if _, err := os.Stat(filepath.Join(dir, "CLAUDE.md")); err == nil {
				return dir, nil
			}
		}
		parent := filepath.Dir(dir)
		if parent == dir {
			return "", errors.New("not inside the Kalpa repo (no recipes/ + CLAUDE.md found); set KALPA_ROOT")
		}
		dir = parent
	}
}

func loadSet() (string, *recipe.Set, error) {
	root, err := repoRoot()
	if err != nil {
		return "", nil, err
	}
	set, err := recipe.LoadAll(filepath.Join(root, "recipes"))
	if err != nil {
		return "", nil, err
	}
	cfg, err := config.Load(root)
	if err != nil {
		return "", nil, err
	}
	set.SetHostPolicy(cfg.HostBuild, cfg.Build.HostTools)
	return root, set, nil
}

func hostArch() string {
	switch runtime.GOARCH {
	case "amd64":
		return "x86_64"
	case "arm64":
		return "aarch64"
	}
	return runtime.GOARCH
}

func selectOrAll(set *recipe.Set, targets []string) ([]*recipe.Recipe, error) {
	if len(targets) == 0 {
		return set.Select(set.Names())
	}
	return set.Select(targets)
}

func cmdCheck(args []string, stdout, stderr io.Writer) error {
	fs := flag.NewFlagSet("check", flag.ContinueOnError)
	targets, err := parse(fs, args)
	if err != nil {
		return err
	}
	_, set, err := loadSet()
	if err != nil {
		return err
	}
	rs, err := selectOrAll(set, targets)
	if err != nil {
		return err
	}
	rs = set.Closure(rs, recipe.BuildDep, recipe.RuntimeDep)
	warnings, err := set.Check(rs)
	if err != nil {
		return err
	}
	for _, w := range warnings {
		fmt.Fprintln(stderr, "warning:", w)
	}
	ext := map[string]bool{}
	for _, e := range set.Edges(rs) {
		if e.External {
			ext[e.To] = true
		}
	}
	fmt.Fprintf(stdout, "%d recipes OK, build graph has no cycles\n", len(rs))
	if len(ext) > 0 {
		names := make([]string, 0, len(ext))
		for n := range ext {
			names = append(names, n)
		}
		sort.Strings(names)
		fmt.Fprintf(stdout, "%d dependencies come from the build host: %s\n", len(names), strings.Join(names, ", "))
	}
	return nil
}

func cmdGraph(args []string, stdout, stderr io.Writer) error {
	fs := flag.NewFlagSet("graph", flag.ContinueOnError)
	format := fs.String("format", "dot", "dot | order")
	targets, err := parse(fs, args)
	if err != nil {
		return err
	}
	_, set, err := loadSet()
	if err != nil {
		return err
	}
	rs, err := selectOrAll(set, targets)
	if err != nil {
		return err
	}
	all := set.Closure(rs, recipe.BuildDep, recipe.RuntimeDep)
	warnings, err := set.Check(all)
	if err != nil {
		return err
	}
	for _, w := range warnings {
		fmt.Fprintln(stderr, "warning:", w)
	}
	switch *format {
	case "dot":
		title := "kalpa"
		if len(targets) > 0 {
			title = strings.Join(targets, " ")
		}
		return set.Dot(stdout, rs, title)
	case "order":
		order, err := set.Order(set.Closure(rs, recipe.BuildDep), recipe.BuildDep)
		if err != nil {
			return err
		}
		for i, r := range order {
			fmt.Fprintf(stdout, "%3d  %s %s-%d\n", i+1, r.Name, r.Version, r.Release)
		}
		return nil
	default:
		return fmt.Errorf("unknown --format %q", *format)
	}
}

func outDir(root string) string {
	if o := os.Getenv("KALPA_OUT"); o != "" {
		return o
	}
	return filepath.Join(root, "out")
}

func keyPath(root string) string {
	if k := os.Getenv("KALPA_KEY"); k != "" {
		return k
	}
	return filepath.Join(root, "keys", "kalpa-dev.key")
}

func loadSigner(root string) (*sign.Signer, error) {
	s, err := sign.LoadSigner(keyPath(root))
	if errors.Is(err, os.ErrNotExist) {
		return nil, fmt.Errorf("no signing key at %s: run `kalpa keygen` first", keyPath(root))
	}
	return s, err
}

func cmdBuild(args []string, stdout, stderr io.Writer) error {
	fs := flag.NewFlagSet("build", flag.ContinueOnError)
	arch := fs.String("arch", hostArch(), "target arch: x86_64 | aarch64")
	jobs := fs.Int("jobs", runtime.NumCPU(), "parallel jobs per build")
	hostTools := fs.Bool("host-tools", false, "build every target with the host's tools, overriding kalpa.toml build.host")
	keep := fs.Bool("keep-work", false, "keep the work directory after a build")
	resume := fs.Bool("resume", false, "carry on an interrupted build in its work directory (long builds)")
	noDeps := fs.Bool("no-deps", false, "build only the named recipes, not their in-repo build dependencies")
	force := fs.Bool("force", false, "rebuild even when an up-to-date package exists")
	targets, err := parse(fs, args)
	if err != nil {
		return err
	}
	if len(targets) == 0 {
		return errors.New("usage: kalpa build [flags] target...")
	}
	root, set, err := loadSet()
	if err != nil {
		return err
	}
	rs, err := set.Select(targets)
	if err != nil {
		return err
	}
	if !*noDeps {
		rs = set.Closure(rs, recipe.BuildDep)
	}
	order, err := set.Order(rs, recipe.BuildDep)
	if err != nil {
		return err
	}
	cfg, err := config.Load(root)
	if err != nil {
		return err
	}
	signer, err := loadSigner(root)
	if err != nil {
		return err
	}
	sb, err := sandbox.New()
	if err != nil {
		return err
	}
	cacheDir := os.Getenv("KALPA_CACHE")
	if cacheDir == "" {
		cacheDir = filepath.Join(root, ".cache", "sources")
	}
	cargoHome := os.Getenv("KALPA_CARGO_HOME")
	if cargoHome == "" {
		cargoHome = filepath.Join(filepath.Dir(cacheDir), "cargo-home")
	}
	opts := build.Options{
		Arch:      *arch,
		PkgDir:    filepath.Join(outDir(root), "packages", *arch),
		WorkDir:   filepath.Join(outDir(root), "work", *arch),
		Cache:     &source.Cache{Dir: cacheDir, Log: stderr},
		Signer:    signer,
		Sandbox:   sb,
		Jobs:      *jobs,
		Base:      cfg.Build.Base,
		KeepWork:  *keep,
		Resume:    *resume,
		CargoHome: cargoHome,
		Log:       stderr,
	}
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt)
	defer stop()
	for _, r := range order {
		hash, err := cfg.RecipeHash(r)
		if err != nil {
			return err
		}
		if !*force {
			if p, ok := upToDate(opts.PkgDir, r, *arch, hash); ok {
				fmt.Fprintf(stdout, "up to date  %s\n", filepath.Base(p))
				continue
			}
		}
		ro := opts
		ro.HostTools = *hostTools || cfg.HostBuild(r)
		ro.Inputs = cfg.InputDirs(r)
		ro.RepoSrc = cfg.RepoDir(r)
		ro.SkipSrc = config.SkipInRepoSource
		ro.Hash = hash
		files, err := build.Recipe(ctx, set, r, ro)
		if err != nil {
			return err
		}
		for _, f := range files {
			sum, err := repo.FileSHA256(f)
			if err != nil {
				return err
			}
			pkg, err := repo.Open(f)
			if err != nil {
				return err
			}
			fmt.Fprintf(stdout, "built  %s  kpk %s  payload %s\n", filepath.Base(f), sum, pkg.Meta.PayloadSHA256)
		}
	}
	return nil
}

// upToDate reports whether r's main package exists and was built from the
// same recipe and source.
func upToDate(dir string, r *recipe.Recipe, arch, h string) (string, bool) {
	m := repo.Meta{Name: r.Name, Version: r.Version, Release: r.Release, Arch: arch}
	p := filepath.Join(dir, m.FileName())
	pkg, err := repo.Open(p)
	if err != nil {
		return "", false
	}
	if h != pkg.Meta.RecipeSHA256 || pkg.Meta.SourceSHA256 != r.Source.SHA256 || pkg.Meta.SourceDateEpoch != build.Epoch(r) {
		return "", false
	}
	return p, true
}

func cmdRepoIndex(args []string, stdout io.Writer) error {
	fs := flag.NewFlagSet("repo index", flag.ContinueOnError)
	arch := fs.String("arch", hostArch(), "arch directory to index")
	if _, err := parse(fs, args); err != nil {
		return err
	}
	root, err := repoRoot()
	if err != nil {
		return err
	}
	signer, err := loadSigner(root)
	if err != nil {
		return err
	}
	dir := filepath.Join(outDir(root), "packages", *arch)
	idx, err := repo.BuildIndex(dir, *arch, signer.Public(), signer)
	if err != nil {
		return err
	}
	fmt.Fprintf(stdout, "indexed %d packages in %s (signed by %s)\n", len(idx.Packages), dir, signer.KeyID())
	return nil
}

func cmdVerify(args []string, stdout io.Writer) error {
	fs := flag.NewFlagSet("verify", flag.ContinueOnError)
	pub := fs.String("key", "", "public key (default: the .pub next to the signing key)")
	files, err := parse(fs, args)
	if err != nil {
		return err
	}
	if len(files) == 0 {
		return errors.New("usage: kalpa verify file.kpk...")
	}
	if *pub == "" {
		root, err := repoRoot()
		if err != nil {
			return err
		}
		*pub = strings.TrimSuffix(keyPath(root), ".key") + ".pub"
	}
	v, err := sign.LoadVerifier(*pub)
	if err != nil {
		return err
	}
	for _, f := range files {
		pkg, err := repo.Open(f)
		if err != nil {
			return err
		}
		if err := pkg.Verify(v); err != nil {
			return err
		}
		m := pkg.Meta
		fmt.Fprintf(stdout, "OK  %s  %s %s-%d %s  %d files, %d bytes installed, key %s\n",
			filepath.Base(f), m.Name, m.Version, m.Release, m.Arch, m.Files, m.InstalledSize, pkg.Sig.KeyID)
	}
	return nil
}

func cmdKeygen(args []string, stdout io.Writer) error {
	fs := flag.NewFlagSet("keygen", flag.ContinueOnError)
	out := fs.String("out", "", "key path without extension (default keys/kalpa-dev)")
	sb := fs.String("secureboot", "", "instead: write Secure Boot PK, KEK and db keys into this folder (e.g. keys/secureboot)")
	if _, err := parse(fs, args); err != nil {
		return err
	}
	if *sb != "" {
		if err := bootfmt.GenerateSecureBootKeys(*sb, "Kalpa OS development"); err != nil {
			return err
		}
		fmt.Fprintf(stdout, "wrote Secure Boot keys PK, KEK, db (.key private, .crt certificates) in %s; db %s\n", *sb, bootfmt.CertFingerprint(filepath.Join(*sb, "db.crt")))
		return nil
	}
	if *out == "" {
		root, err := repoRoot()
		if err != nil {
			return err
		}
		*out = strings.TrimSuffix(keyPath(root), ".key")
	}
	if err := os.MkdirAll(filepath.Dir(*out), 0o755); err != nil {
		return err
	}
	id, err := sign.Generate(*out)
	if err != nil {
		return err
	}
	fmt.Fprintf(stdout, "wrote %s.key (private, keep it out of git) and %s.pub, key id %s\n", *out, *out, id)
	return nil
}

func cmdUnpack(args []string, stdout io.Writer) error {
	fs := flag.NewFlagSet("unpack", flag.ContinueOnError)
	arch := fs.String("arch", hostArch(), "arch of packages named without a path")
	pos, err := parse(fs, args)
	if err != nil {
		return err
	}
	if len(pos) < 2 {
		return errors.New("usage: kalpa unpack [--arch A] DIR pkg-name|file.kpk...")
	}
	root, err := repoRoot()
	if err != nil {
		return err
	}
	v, err := sign.LoadVerifier(strings.TrimSuffix(keyPath(root), ".key") + ".pub")
	if err != nil {
		return err
	}
	dir := filepath.Join(outDir(root), "packages", *arch)
	byName := map[string]string{}
	files, _ := filepath.Glob(filepath.Join(dir, "*.kpk"))
	for _, f := range files {
		if p, err := repo.Open(f); err == nil {
			byName[p.Meta.Name] = f
		}
	}
	for _, name := range pos[1:] {
		f := name
		if !strings.HasSuffix(name, ".kpk") {
			if f = byName[name]; f == "" {
				return fmt.Errorf("no %s package named %q in %s", *arch, name, dir)
			}
		}
		p, err := repo.Open(f)
		if err != nil {
			return err
		}
		if err := p.Verify(v); err != nil {
			return err
		}
		if err := p.Extract(pos[0]); err != nil {
			return err
		}
		fmt.Fprintf(stdout, "unpacked %s\n", filepath.Base(f))
	}
	return nil
}

func cmdCompose(args []string, stdout, stderr io.Writer) error {
	fs := flag.NewFlagSet("compose", flag.ContinueOnError)
	rootPW := fs.String("root-password", "", "development images: set this root password (never for releases)")
	version := fs.String("version", "", "IMAGE_VERSION (default: newest package date, YYYYMMDD.HHMMSS)")
	server := fs.String("update-server", "", "update server URL written into the image")
	channel := fs.String("channel", "dev", "update channel written into the image")
	relKey := fs.String("release-key", "keys/kalpa-release-dev.pub", "public release key put into the image")
	sbKeys := fs.String("secureboot-keys", "keys/secureboot", "folder with db.key/db.crt: sign systemd-boot and the UKIs (skipped when missing)")
	add := fs.String("add", "", "extra packages, comma-separated (tests)")
	pos, err := parse(fs, args)
	if err != nil {
		return err
	}
	if len(pos) != 1 {
		return errors.New("usage: kalpa compose [--root-password PW] pc|rpi5|aarch64")
	}
	root, set, err := loadSet()
	if err != nil {
		return err
	}
	cfg, err := config.Load(root)
	if err != nil {
		return err
	}
	im, err := image.Load(filepath.Join(root, imagePath(pos[0])))
	if err != nil {
		return err
	}
	v, err := sign.LoadVerifier(strings.TrimSuffix(keyPath(root), ".key") + ".pub")
	if err != nil {
		return err
	}
	hash := ""
	if *rootPW != "" {
		if hash, err = compose.HashPassword(*rootPW, im.Name); err != nil {
			return err
		}
	}
	res, err := compose.Run(compose.Options{
		Image: im, Set: set, Config: cfg, RepoRoot: root,
		PkgDir:   filepath.Join(outDir(root), "packages", im.Arch),
		OutDir:   filepath.Join(outDir(root), "images", im.Name),
		WorkDir:  filepath.Join(outDir(root), "work", "compose-"+im.Name),
		Verifier: v, RootPassword: hash, Log: stderr,
		Version: *version, UpdateServer: *server, Channel: *channel,
		ReleaseKey: filepath.Join(root, *relKey), Extra: splitList(*add),
		SecureBootDir: filepath.Join(root, *sbKeys),
	})
	if err != nil {
		return err
	}
	fmt.Fprintf(stdout, "composed %s  version %s  sha256 %s  kernel %s  %d packages\n", res.Disk, res.Version, res.SHA256, res.Kernel, len(res.Packages))
	return nil
}

func splitList(s string) []string {
	var out []string
	for _, f := range strings.Split(s, ",") {
		if f = strings.TrimSpace(f); f != "" {
			out = append(out, f)
		}
	}
	return out
}
