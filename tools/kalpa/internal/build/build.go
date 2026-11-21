// Package build runs a recipe end to end: fetch, unpack, sandboxed build,
// split, and signed packages.
package build

import (
	"context"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path"
	"path/filepath"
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
	HostTools bool // stage 0: use the host's /usr instead of a sysroot from our packages
	KeepWork  bool
	Log       io.Writer
}

// Epoch is SOURCE_DATE_EPOCH for r: $SOURCE_DATE_EPOCH if set, else the time
// of the last commit touching the recipe folder, else FallbackEpoch.
func Epoch(r *recipe.Recipe) int64 {
	if v := os.Getenv("SOURCE_DATE_EPOCH"); v != "" {
		if n, err := strconv.ParseInt(v, 10, 64); err == nil {
			return n
		}
	}
	out, err := exec.Command("git", "-C", r.Dir, "log", "-1", "--format=%ct", "--", ".").Output()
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
	epoch := Epoch(r)
	recipeHash, err := r.Hash()
	if err != nil {
		return nil, err
	}
	o.logf("==> %s %s-%d (%s, epoch %d)", r.Name, r.Version, r.Release, o.Arch, epoch)

	archive, err := o.Cache.Fetch(ctx, r.SourceURL(), r.Source.SHA256)
	if err != nil {
		return nil, err
	}

	work := filepath.Join(o.WorkDir, r.Name)
	if err := os.RemoveAll(work); err != nil {
		return nil, err
	}
	dirs := map[string]string{}
	for _, d := range []string{"src", "obj", "dest", "home"} {
		dirs[d] = filepath.Join(work, d)
		if err := os.MkdirAll(dirs[d], 0o755); err != nil {
			return nil, err
		}
	}
	if !o.KeepWork {
		defer os.RemoveAll(work)
	}
	if err := source.Extract(archive, dirs["src"]); err != nil {
		return nil, err
	}

	// Host-tools mode (stage 0/1): the host's /usr runs the build, and the
	// packages of in-repo build deps are unpacked into a deps tree that is
	// bound at /sysroot, with its tools/ folder also at /tools.
	// Sysroot mode: the deps tree is the whole root.
	root, deps := "", filepath.Join(work, "deps")
	if err := o.assembleSysroot(set, r, deps, o.HostTools); err != nil {
		return nil, err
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
	if o.HostTools {
		binds = append(binds, sandbox.Bind{Src: deps, Dst: builder.SysrootDir})
		if fi, err := os.Stat(filepath.Join(deps, "tools")); err == nil && fi.IsDir() {
			binds = append(binds, sandbox.Bind{Src: filepath.Join(deps, "tools"), Dst: builder.ToolsDir})
		}
	}
	env := builder.Env(r, o.Arch, epoch, o.Jobs)
	run := func(steps []builder.Step, network bool) error {
		for _, st := range steps {
			o.logf("  -> %s", st.Name)
			err := o.Sandbox.Run(ctx, sandbox.Spec{
				Root: root, Binds: binds, Network: network,
				Dir: st.Dir, Args: st.Args, Env: append(append([]string{}, env...), st.Env...),
				Stdout: o.Log, Stderr: o.Log,
			})
			if err != nil {
				return fmt.Errorf("%s: step %q: %w", r.Name, st.Name, err)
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
	return written, nil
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
		if _, inRepo := set.Provider(pkg); hostTools && !inRepo {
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
	for _, d := range r.Deps.Build {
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
	for _, d := range []string{builder.SrcDir, builder.ObjDir, builder.RecipeDir, builder.HomeDir, builder.DestDir, "/proc", "/dev", "/tmp"} {
		if err := os.MkdirAll(filepath.Join(root, d), 0o755); err != nil {
			return err
		}
	}
	o.logf("    sysroot: %d packages", len(names))
	return nil
}

// packagesIn opens every .kpk in dir, keyed by package name. If a name has
// several builds, the highest release wins.
func packagesIn(dir string) (map[string]*repo.Package, error) {
	files, _ := filepath.Glob(filepath.Join(dir, "*.kpk"))
	sort.Strings(files)
	out := map[string]*repo.Package{}
	for _, f := range files {
		p, err := repo.Open(f)
		if err != nil {
			return nil, err
		}
		if cur, ok := out[p.Meta.Name]; !ok || p.Meta.Release >= cur.Meta.Release {
			out[p.Meta.Name] = p
		}
	}
	return out, nil
}
