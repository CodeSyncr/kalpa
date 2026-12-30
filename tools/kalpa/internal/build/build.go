// Package build runs a recipe end to end: fetch, unpack, sandboxed build,
// split, and signed packages.
package build

import (
	"context"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"os/exec"
	"path"
	"path/filepath"
	"runtime/debug"
	"sort"
	"strconv"
	"strings"
	"time"

	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/builder"
	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/recipe"
	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/repo"
	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/sandbox"
	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/sign"
	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/source"
)

// FallbackEpoch is used for recipes that have never been committed: 1980-01-01,
// the earliest date zip and many archivers accept.
const FallbackEpoch int64 = 315532800

// Options configure a build.
type Options struct {
	Arch      string
	PkgDir    string // where .kpk files go (out/packages/<arch>)
	WorkDir   string // scratch space (out/work/<arch>)
	Cache     *source.Cache
	Signer    *sign.Signer
	Sandbox   sandbox.Sandbox
	Jobs      int
	HostTools bool                   // build with the host's /usr (cross builds) instead of a root of our packages
	Base      []string               // native builds: packages always unpacked into the root
	Inputs    []string               // extra repo folders, bound at /build/inputs/<name>
	Hash      string                 // recipe hash including inputs (default: r.Hash())
	RepoSrc   string                 // absolute folder of a repo: source
	SkipSrc   func(name string) bool // files of RepoSrc left out of the build
	KeepWork  bool
	// Resume picks up an interrupted build: the work folder's source,
	// sysroot and objects are kept (unpacking them again would give them new
	// times and rebuild everything), and the build system carries on where it
	// stopped. For long builds; a work folder from another recipe hash is
	// started clean.
	Resume bool
	// CargoHome, if set, is a CARGO_HOME shared by cargo builds, so crates
	// are downloaded once rather than by every build. Cargo checks each
	// crate against the lock file's checksum when it downloads it, and its
	// own lock in this folder keeps builds that run at once apart.
	CargoHome string
	Log       io.Writer
}

// Epoch is SOURCE_DATE_EPOCH for r: $SOURCE_DATE_EPOCH if set, else the time
// of the last commit touching the recipe folder, else FallbackEpoch.
func Epoch(r *recipe.Recipe, more ...string) int64 {
	if v := os.Getenv("SOURCE_DATE_EPOCH"); v != "" {
		if n, err := strconv.ParseInt(v, 10, 64); err == nil {
			return n
		}
	}
	args := []string{"-C", r.Dir, "log", "-1", "--format=%ct", "--", "."}
	for _, m := range more {
		if rel, err := filepath.Rel(r.Dir, m); err == nil {
			args = append(args, rel)
		}
	}
	out, err := exec.Command("git", args...).Output()
	if err == nil {
		if n, err := strconv.ParseInt(strings.TrimSpace(string(out)), 10, 64); err == nil && n > 0 {
			return n
		}
	}
	return FallbackEpoch
}

func (o *Options) logf(format string, a ...any) {
	if o.Log != nil {
		fmt.Fprintf(o.Log, format+"\n", a...)
	}
}

// Recipe builds r and returns the package files it wrote.
func Recipe(ctx context.Context, set *recipe.Set, r *recipe.Recipe, o Options) ([]string, error) {
	if !r.Supports(o.Arch) {
		return nil, fmt.Errorf("%s does not build for %s (arch = %v)", r.Name, o.Arch, r.Arch)
	}
	start := time.Now()
	var epochPaths []string
	if o.RepoSrc != "" {
		epochPaths = append(epochPaths, o.RepoSrc)
	}
	epoch := Epoch(r, epochPaths...)
	recipeHash := o.Hash
	if recipeHash == "" {
		var err error
		if recipeHash, err = r.Hash(); err != nil {
			return nil, err
		}
	}
	o.logf("==> %s %s-%d (%s, epoch %d)", r.Name, r.Version, r.Release, o.Arch, epoch)
	var err error

	archive := ""
	local, isLocal := r.LocalSource()
	_, isRepo := r.RepoSource()
	if !isLocal && !isRepo {
		if archive, err = o.Cache.Fetch(ctx, r.SourceURL(), r.Source.SHA256); err != nil {
			return nil, err
		}
	}

	extras := map[string]string{} // file name -> cached path
	for _, e := range r.ExtraFor(o.Arch) {
		p, err := o.Cache.Fetch(ctx, e.URL, e.SHA256)
		if err != nil {
			return nil, err
		}
		extras[e.FileName()] = p
	}

	work := filepath.Join(o.WorkDir, r.Name)
	hashFile := filepath.Join(work, ".recipe-hash")
	resume := false
	if o.Resume {
		if _, err := os.Stat(filepath.Join(work, "obj")); err == nil {
			prev, err := os.ReadFile(hashFile)
			switch {
			case err == nil && strings.TrimSpace(string(prev)) != recipeHash:
				o.logf("    resume: the work folder is from another recipe hash; starting clean")
			case err != nil:
				o.logf("    resume: the work folder was never completely filled; starting clean")
			default:
				resume = true
			}
		}
	}
	if resume {
		o.logf("    resuming in %s", work)
		if err := os.RemoveAll(filepath.Join(work, "dest")); err != nil {
			return nil, err
		}
	} else if err := os.RemoveAll(work); err != nil {
		return nil, err
	}
	dirs := map[string]string{}
	for _, d := range []string{"src", "obj", "dest", "home"} {
		dirs[d] = filepath.Join(work, d)
		if err := os.MkdirAll(dirs[d], 0o755); err != nil {
			return nil, err
		}
	}
	// Keep the work folder when the build fails, so a long build (WebKit) can
	// carry on with --resume instead of starting again.
	done := false
	if !o.KeepWork {
		defer func() {
			if done {
				os.RemoveAll(work)
			} else {
				o.logf("    kept %s; fix the failure and rerun with --resume to carry on", work)
			}
		}()
	}
	if resume {
		// The source is already in place.
	} else if o.RepoSrc != "" {
		if err := copyTreeSkip(o.RepoSrc, dirs["src"], o.SkipSrc); err != nil {
			return nil, err
		}
	} else if isLocal {
		if err := copyTree(filepath.Join(r.Dir, local), dirs["src"]); err != nil {
			return nil, err
		}
	} else if err := source.Extract(archive, dirs["src"]); errors.Is(err, source.ErrNotArchive) {
		// A single-file source lands in the tree under its URL's name.
		b, err := os.ReadFile(archive)
		if err != nil {
			return nil, err
		}
		if err := os.WriteFile(filepath.Join(dirs["src"], path.Base(r.SourceURL())), b, 0o644); err != nil {
			return nil, err
		}
	} else if err != nil {
		return nil, err
	}

	// Host-tools mode (stage 0/1): the host's /usr runs the build, and the
	// packages of in-repo build deps are unpacked into a deps tree that is
	// bound at /sysroot, with its tools/ folder also at /tools.
	// Sysroot mode: the deps tree is the whole root.
	root, deps := "", filepath.Join(work, "deps")
	if !resume {
		if err := o.assembleSysroot(set, r, deps, o.HostTools); err != nil {
			return nil, err
		}
		// Unpacking read every package (a couple of GB): the compilers need that
		// memory more than this process does while it waits for them.
		debug.FreeOSMemory()
		// Written last: from here on the work folder can be resumed in.
		if err := os.WriteFile(hashFile, []byte(recipeHash+"\n"), 0o644); err != nil {
			return nil, err
		}
	}
	if !o.HostTools {
		root = deps
	}

	plan, err := builder.For(r, o.Jobs)
	if err != nil {
		return nil, err
	}
	recipeDir, err := filepath.Abs(r.Dir)
	if err != nil {
		return nil, err
	}
	binds := []sandbox.Bind{
		{Src: dirs["src"], Dst: builder.SrcDir, RW: true},
		{Src: dirs["obj"], Dst: builder.ObjDir, RW: true},
		{Src: dirs["dest"], Dst: builder.DestDir, RW: true},
		{Src: dirs["home"], Dst: builder.HomeDir, RW: true},
		{Src: recipeDir, Dst: builder.RecipeDir},
	}
	if o.CargoHome != "" && r.Build.System == "cargo" {
		for _, d := range []string{o.CargoHome, filepath.Join(dirs["home"], "cargo")} {
			if err := os.MkdirAll(d, 0o755); err != nil {
				return nil, err
			}
		}
		binds = append(binds, sandbox.Bind{Src: o.CargoHome, Dst: builder.HomeDir + "/cargo", RW: true})
	}
	for _, in := range o.Inputs {
		binds = append(binds, sandbox.Bind{Src: in, Dst: builder.InputsDir + "/" + filepath.Base(in)})
	}
	if len(extras) > 0 {
		dir := filepath.Join(work, "extra")
		if err := linkExtras(dir, extras); err != nil {
			return nil, err
		}
		binds = append(binds, sandbox.Bind{Src: dir, Dst: builder.ExtraDir})
		if root != "" {
			if err := os.MkdirAll(filepath.Join(root, builder.ExtraDir), 0o755); err != nil {
				return nil, err
			}
		}
	}
	if o.HostTools {
		binds = append(binds, sandbox.Bind{Src: deps, Dst: builder.SysrootDir})
		if fi, err := os.Stat(filepath.Join(deps, "tools")); err == nil && fi.IsDir() {
			binds = append(binds, sandbox.Bind{Src: filepath.Join(deps, "tools"), Dst: builder.ToolsDir})
		}
	}
	if root != "" && len(plan.Fetch) > 0 {
		// Mount points for the host's name-resolution and CA files (fetch only).
		for _, e := range sandbox.NetEtc {
			dst := filepath.Join(root, e)
			if _, err := os.Lstat(dst); err == nil {
				continue
			}
			if err := os.MkdirAll(filepath.Dir(dst), 0o755); err != nil {
				return nil, err
			}
			fi, err := os.Stat(e)
			if err == nil && fi.IsDir() {
				err = os.Mkdir(dst, 0o755)
			} else {
				err = os.WriteFile(dst, nil, 0o644)
			}
			if err != nil {
				return nil, err
			}
		}
	}
	env := builder.Env(r, o.Arch, epoch, o.Jobs)
	// The source of a resumed build already has its patches: applying one
	// twice fails. Each is noted here once it is in.
	patchedFile := filepath.Join(work, ".patched")
	patched := map[string]bool{}
	if b, err := os.ReadFile(patchedFile); err == nil {
		for _, name := range strings.Split(string(b), "\n") {
			patched[name] = true
		}
	}
	run := func(steps []builder.Step, network bool) error {
		for _, st := range steps {
			isPatch := strings.HasPrefix(st.Name, "patch ")
			if isPatch && patched[st.Name] {
				o.logf("  -> %s: already applied", st.Name)
				continue
			}
			o.logf("  -> %s", st.Name)
			err := o.Sandbox.Run(ctx, sandbox.Spec{
				Root: root, Binds: binds, Network: network,
				Dir: st.Dir, Args: st.Args, Env: append(append([]string{}, env...), st.Env...),
				Stdout: o.Log, Stderr: o.Log,
			})
			if err != nil {
				return fmt.Errorf("%s: step %q: %w", r.Name, st.Name, err)
			}
			if isPatch {
				if err := appendLine(patchedFile, st.Name); err != nil {
					return err
				}
			}
		}
		return nil
	}
	if err := run(plan.Fetch, true); err != nil {
		return nil, err
	}
	if err := run(plan.Build, false); err != nil {
		return nil, err
	}

	// Libtool archives record build paths and break later links; info/dir is
	// rebuilt per system and differs with install order. Never package them.
	las, _ := filepath.Glob(filepath.Join(dirs["dest"], "usr/lib/*.la"))
	for _, f := range append(las, filepath.Join(dirs["dest"], "usr/share/info/dir")) {
		os.Remove(f)
	}

	parts, err := Split(dirs["dest"], r)
	if err != nil {
		return nil, err
	}
	var written []string
	for _, pkg := range r.Provides() {
		depends := append([]string{}, r.Deps.Runtime...)
		if pkg == r.Name {
			depends = append(depends, r.SplitNames()...)
		}
		meta := repo.Meta{
			Name: pkg, Version: r.Version, Release: r.Release, Arch: o.Arch,
			License: r.License, Description: r.Description, Depends: depends,
			Recipe: r.Name, RecipeSHA256: recipeHash, SourceSHA256: r.Source.SHA256,
			SourceDateEpoch: epoch,
		}
		p, err := repo.Write(o.PkgDir, dirs["dest"], parts[pkg], meta, o.Signer)
		if err != nil {
			return nil, err
		}
		written = append(written, p)
	}
	o.logf("    done in %s", time.Since(start).Round(time.Second))
	done = true
	return written, nil
}

func appendLine(file, line string) error {
	f, err := os.OpenFile(file, os.O_APPEND|os.O_CREATE|os.O_WRONLY, 0o644)
	if err != nil {
		return err
	}
	_, err = f.WriteString(line + "\n")
	return errors.Join(err, f.Close())
}

// Split assigns every installed path under dest to one of r's packages.
// A file goes to the first split (in name order) with a matching pattern; a
// pattern that matches a directory takes everything below it. Everything
// else, including empty directories, goes to the main package. A split whose
// patterns match nothing is an error, so typos don't produce empty packages.
func Split(dest string, r *recipe.Recipe) (map[string][]string, error) {
	all, err := repo.Collect(dest)
	if err != nil {
		return nil, err
	}
	isDir := map[string]bool{}
	for _, p := range all {
		fi, err := os.Lstat(filepath.Join(dest, filepath.FromSlash(p)))
		if err != nil {
			return nil, err
		}
		isDir[p] = fi.IsDir()
	}
	splits := r.SplitNames()
	owner := func(p string) string {
		for _, s := range splits {
			for _, g := range r.Split[s] {
				for cur := p; cur != "."; cur = path.Dir(cur) {
					if ok, _ := path.Match(g, cur); ok {
						return s
					}
				}
			}
		}
		return r.Name
	}
	files := map[string][]string{}
	hasFiles := map[string]bool{} // dirs that contain a file somewhere below
	for _, p := range all {
		if isDir[p] {
			continue
		}
		o := owner(p)
		files[o] = append(files[o], p)
		for d := path.Dir(p); d != "."; d = path.Dir(d) {
			hasFiles[d] = true
		}
	}
	for _, s := range splits {
		if len(files[s]) == 0 {
			return nil, fmt.Errorf("%s: split package %q matched no files (patterns %v)", r.Name, s, r.Split[s])
		}
	}
	out := map[string][]string{}
	for _, pkg := range r.Provides() {
		out[pkg] = repo.WithParents(files[pkg])
	}
	for _, p := range all {
		if isDir[p] && !hasFiles[p] {
			out[r.Name] = append(out[r.Name], p)
		}
	}
	out[r.Name] = repo.WithParents(out[r.Name])
	sort.Strings(out[r.Name])
	return out, nil
}

// assembleSysroot unpacks the packages r needs to build (its build deps and
// their runtime deps) into root. With hostTools, deps that no recipe produces
// are taken from the host and skipped here.
func (o *Options) assembleSysroot(set *recipe.Set, r *recipe.Recipe, root string, hostTools bool) error {
	if err := os.MkdirAll(root, 0o755); err != nil {
		return err
	}
	have, err := packagesIn(o.PkgDir)
	if err != nil {
		return err
	}
	need := map[string]bool{}
	var visit func(pkg string) error
	visit = func(pkg string) error {
		if need[pkg] {
			return nil
		}
		if _, inRepo := set.Provider(pkg); hostTools && (!inRepo || set.FromHost(r, pkg)) {
			return nil
		}
		need[pkg] = true
		p, ok := have[pkg]
		if !ok {
			return fmt.Errorf("%s needs %q to build, but there is no package for it in %s (build it first, or use --host-tools to take it from the host)", r.Name, pkg, o.PkgDir)
		}
		for _, d := range p.Meta.Depends {
			if err := visit(d); err != nil {
				return err
			}
		}
		return nil
	}
	roots := append([]string{}, r.Deps.Build...)
	if !hostTools {
		roots = append(roots, o.Base...)
	}
	for _, d := range roots {
		if err := visit(d); err != nil {
			return err
		}
	}
	names := make([]string, 0, len(need))
	for n := range need {
		names = append(names, n)
	}
	sort.Strings(names)
	for _, n := range names {
		if err := have[n].Verify(o.Signer.Public()); err != nil {
			return err
		}
		if err := have[n].Extract(root); err != nil {
			return err
		}
	}
	if hostTools {
		o.logf("    deps: %d packages", len(names))
		return nil
	}
	// Mount points for the sandbox: the root is bound read-only.
	mounts := []string{builder.SrcDir, builder.ObjDir, builder.RecipeDir, builder.HomeDir, builder.DestDir, "/proc", "/dev", "/tmp"}
	for _, in := range o.Inputs {
		mounts = append(mounts, builder.InputsDir+"/"+filepath.Base(in))
	}
	for _, d := range mounts {
		if err := os.MkdirAll(filepath.Join(root, d), 0o755); err != nil {
			return err
		}
	}
	o.logf("    sysroot: %d packages", len(names))
	return nil
}

// packagesIn opens every .kpk in dir, keyed by package name. If a name has
// several builds, the newest (version, then release) wins.
func packagesIn(dir string) (map[string]*repo.Package, error) {
	files, _ := filepath.Glob(filepath.Join(dir, "*.kpk"))
	sort.Strings(files)
	out := map[string]*repo.Package{}
	for _, f := range files {
		p, err := repo.Open(f)
		if err != nil {
			return nil, err
		}
		if cur, ok := out[p.Meta.Name]; !ok || p.Meta.Newer(&cur.Meta) {
			out[p.Meta.Name] = p
		}
	}
	return out, nil
}

// copyTree copies a local source folder (files, folders, symlinks) to dst.
func copyTree(src, dst string) error { return copyTreeSkip(src, dst, nil) }

// copyTreeSkip copies src to dst, leaving out names skip reports.
func copyTreeSkip(src, dst string, skip func(string) bool) error {
	return filepath.WalkDir(src, func(p string, d os.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if skip != nil && p != src && skip(d.Name()) {
			if d.IsDir() {
				return filepath.SkipDir
			}
			return nil
		}
		rel, _ := filepath.Rel(src, p)
		out := filepath.Join(dst, rel)
		info, err := d.Info()
		if err != nil {
			return err
		}
		switch {
		case d.IsDir():
			return os.MkdirAll(out, 0o755)
		case info.Mode()&os.ModeSymlink != 0:
			t, err := os.Readlink(p)
			if err != nil {
				return err
			}
			return os.Symlink(t, out)
		default:
			b, err := os.ReadFile(p)
			if err != nil {
				return err
			}
			return os.WriteFile(out, b, info.Mode().Perm())
		}
	})
}

// linkExtras puts each source.extra file (name -> cached path) in dir:
// hard-linked to the cache, or copied where it can't be linked. A resumed
// build finds the last run's links there; each is removed first, because
// copying onto a link would empty the cached file it shares.
func linkExtras(dir string, extras map[string]string) error {
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return err
	}
	for name, p := range extras {
		dst := filepath.Join(dir, name)
		if err := os.Remove(dst); err != nil && !errors.Is(err, fs.ErrNotExist) {
			return err
		}
		if err := os.Link(p, dst); err != nil {
			if err := copyFile(p, dst); err != nil {
				return err
			}
		}
	}
	return nil
}

func copyFile(src, dst string) error {
	in, err := os.Open(src)
	if err != nil {
		return err
	}
	defer in.Close()
	out, err := os.OpenFile(dst, os.O_CREATE|os.O_WRONLY|os.O_TRUNC, 0o644)
	if err != nil {
		return err
	}
	if _, err := io.Copy(out, in); err != nil {
		out.Close()
		return err
	}
	return out.Close()
}
