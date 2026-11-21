// Package recipe reads and validates recipe.toml files (CLAUDE.md §6.1).
package recipe

import (
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"path"
	"path/filepath"
	"regexp"
	"sort"
	"strings"

	"github.com/BurntSushi/toml"
)

// Arches Kalpa builds for.
var Arches = []string{"x86_64", "aarch64"}

// Systems are the build-system drivers a recipe may name.
var Systems = []string{"meson", "cmake", "autotools", "cargo", "go", "make", "custom"}

// Recipe is one component's recipe.toml.
type Recipe struct {
	Name        string   `toml:"name"`
	Version     string   `toml:"version"`
	Release     int      `toml:"release"`
	License     []string `toml:"license"`
	Description string   `toml:"description"`
	Arch        []string `toml:"arch"`

	Source Source              `toml:"source"`
	Deps   Deps                `toml:"deps"`
	Build  Build               `toml:"build"`
	Split  map[string][]string `toml:"split"`

	// Filled by Load, not by the file.
	Dir    string   `toml:"-"` // directory holding recipe.toml
	Groups []string `toml:"-"` // folders between recipes/ and Dir
}

type Source struct {
	URL     string   `toml:"url"`
	SHA256  string   `toml:"sha256"`
	Patches []string `toml:"patches"`
	// Extra files the build reads as they are (not extracted), bound
	// read-only at /build/extra/<file name>: e.g. Rust's stage0 compilers
	// (docs/adr/0014-rust-toolchain.md).
	Extra []Extra `toml:"extra"`
}

type Deps struct {
	Build   []string `toml:"build"`
	Runtime []string `toml:"runtime"`
}

type Build struct {
	System        string   `toml:"system"`
	ConfigureArgs []string `toml:"configure_args"`
	Script        string   `toml:"script"`
}

var (
	nameRe    = regexp.MustCompile(`^[a-z0-9][a-z0-9+._-]*$`)
	versionRe = regexp.MustCompile(`^[A-Za-z0-9._+~]+$`)
	sha256Re  = regexp.MustCompile(`^[0-9a-f]{64}$`)
)

// Error lists every problem found in one recipe file.
type Error struct {
	File     string
	Problems []string
}

func (e *Error) Error() string {
	return e.File + ":\n  - " + strings.Join(e.Problems, "\n  - ")
}

// Load reads dir/recipe.toml, validates it and returns it.
// root is the recipes/ directory and is used to derive the recipe's groups;
// pass "" when the recipe isn't inside a recipes tree.
func Load(root, dir string) (*Recipe, error) {
	file := filepath.Join(dir, "recipe.toml")
	var r Recipe
	md, err := toml.DecodeFile(file, &r)
	if err != nil {
		return nil, &Error{File: file, Problems: []string{err.Error()}}
	}
	r.Dir = dir
	if root != "" {
		if rel, err := filepath.Rel(root, dir); err == nil && !strings.HasPrefix(rel, "..") {
			parts := strings.Split(filepath.ToSlash(rel), "/")
			r.Groups = parts[:len(parts)-1]
		}
	}
	var problems []string
	for _, k := range md.Undecoded() {
		problems = append(problems, fmt.Sprintf("unknown key %q", k.String()))
	}
	problems = append(problems, r.validate()...)
	if len(problems) > 0 {
		return nil, &Error{File: file, Problems: problems}
	}
	return &r, nil
}

func contains(list []string, s string) bool {
	for _, x := range list {
		if x == s {
			return true
		}
	}
	return false
}

func (r *Recipe) validate() []string {
	var p []string
	add := func(format string, a ...any) { p = append(p, fmt.Sprintf(format, a...)) }

	switch {
	case r.Name == "":
		add("name is required")
	case !nameRe.MatchString(r.Name):
		add("name %q must match %s", r.Name, nameRe)
	case r.Dir != "" && filepath.Base(r.Dir) != r.Name:
		add("name %q must match its directory %q", r.Name, filepath.Base(r.Dir))
	}
	switch {
	case r.Version == "":
		add("version is required")
	case !versionRe.MatchString(r.Version):
		add("version %q may only use letters, digits and . _ + ~ (no '-')", r.Version)
	}
	if r.Release < 1 {
		add("release must be 1 or more")
	}
	if len(r.License) == 0 {
		add("license needs at least one entry")
	}
	if strings.TrimSpace(r.Description) == "" {
		add("description is required")
	} else if len(r.Description) > 140 {
		add("description is %d characters; keep it to 140", len(r.Description))
	}
	if len(r.Arch) == 0 {
		add("arch needs at least one of %v", Arches)
	}
	for _, a := range r.Arch {
		if !contains(Arches, a) {
			add("arch %q is not one of %v", a, Arches)
		}
	}

	// source
	if dir, ok := r.LocalSource(); ok {
		// Files kept in the recipe folder: already covered by the recipe hash.
		if dir == "" || dir != filepath.Base(dir) {
			add("source.url local:<folder> must name a folder next to recipe.toml")
		} else if r.Dir != "" {
			if fi, err := os.Stat(filepath.Join(r.Dir, dir)); err != nil || !fi.IsDir() {
				add("local source folder %q not found", dir)
			}
		}
		if r.Source.SHA256 != "" {
			add("source.sha256 must be empty for a local: source")
		}
	} else if rp, ok := r.RepoSource(); ok {
		if rp == "" || filepath.IsAbs(rp) || filepath.Clean(rp) != rp || strings.HasPrefix(rp, "..") {
			add("source.url repo:<path> must be a clean path inside the repo, such as repo:daemons/kalpad")
		}
		if r.Source.SHA256 != "" {
			add("source.sha256 must be empty for a repo: source")
		}
	} else {
		switch u := r.Source.URL; {
		case u == "":
			add("source.url is required")
		case !strings.HasPrefix(u, "https://") && !strings.HasPrefix(u, "file://"):
			add("source.url must be https://, file://, local:<folder> or repo:<path>")
		}
		if !sha256Re.MatchString(r.Source.SHA256) {
			add("source.sha256 must be 64 lowercase hex characters (got %q)", r.Source.SHA256)
		}
	}
	seen := map[string]bool{}
	for _, e := range r.Source.Extra {
		if !strings.HasPrefix(e.URL, "https://") {
			add("source.extra url %q must be https://", e.URL)
		}
		if !sha256Re.MatchString(e.SHA256) {
			add("source.extra %q: sha256 must be 64 lowercase hex characters", e.URL)
		}
		if e.Arch != "" && !contains(Arches, e.Arch) {
			add("source.extra %q: arch %q is not one of %v", e.URL, e.Arch, Arches)
		}
		if e.Name != "" && (strings.ContainsAny(e.Name, "/\\") || e.Name == "." || e.Name == "..") {
			add("source.extra name %q must be a plain file name", e.Name)
		}
		key := e.Arch + "/" + e.FileName()
		if seen[key] {
			add("source.extra has two files named %q for the same arch", e.FileName())
		}
		seen[key] = true
	}
	for _, patch := range r.Source.Patches {
		if patch != filepath.Base(patch) || !strings.HasSuffix(patch, ".patch") {
			add("patch %q must be a bare file name ending in .patch", patch)
			continue
		}
		if r.Dir != "" {
			if _, err := os.Stat(filepath.Join(r.Dir, "patches", patch)); err != nil {
				add("patch %q not found in patches/", patch)
			}
		}
	}

	// deps
	for _, d := range append(append([]string{}, r.Deps.Build...), r.Deps.Runtime...) {
		if !nameRe.MatchString(d) {
			add("dependency %q is not a valid package name", d)
		}
	}
	if dup := duplicates(r.Deps.Build); dup != "" {
		add("deps.build lists %q twice", dup)
	}
	if dup := duplicates(r.Deps.Runtime); dup != "" {
		add("deps.runtime lists %q twice", dup)
	}

	// build
	switch {
	case r.Build.System == "":
		add("build.system is required, one of %v", Systems)
	case !contains(Systems, r.Build.System):
		add("build.system %q is not one of %v", r.Build.System, Systems)
	case r.Build.System == "custom" && r.Build.Script == "":
		add(`build.script is required when build.system = "custom"`)
	case r.Build.System != "custom" && r.Build.Script != "":
		add(`build.script is only allowed when build.system = "custom"`)
	}
	if s := r.Build.Script; s != "" {
		if s != filepath.Base(s) {
			add("build.script %q must be a file next to recipe.toml", s)
		} else if r.Dir != "" {
			if _, err := os.Stat(filepath.Join(r.Dir, s)); err != nil {
				add("build.script %q not found", s)
			}
		}
	}

	// split
	for _, name := range r.SplitNames() {
		globs := r.Split[name]
		if !nameRe.MatchString(name) {
			add("split package %q is not a valid package name", name)
		}
		if name == r.Name {
			add("split package %q has the recipe's own name", name)
		}
		if len(globs) == 0 {
			add("split package %q has no file patterns", name)
		}
		for _, g := range globs {
			if strings.HasPrefix(g, "/") || strings.Contains(g, "..") {
				add("split pattern %q must be relative to the install root, without ..", g)
			} else if _, err := path.Match(g, ""); err != nil {
				add("split pattern %q: %v", g, err)
			}
		}
	}
	return p
}

func duplicates(list []string) string {
	seen := map[string]bool{}
	for _, s := range list {
		if seen[s] {
			return s
		}
		seen[s] = true
	}
	return ""
}

// SplitNames returns the split package names in sorted order.
func (r *Recipe) SplitNames() []string {
	names := make([]string, 0, len(r.Split))
	for n := range r.Split {
		names = append(names, n)
	}
	sort.Strings(names)
	return names
}

// Provides lists every package name this recipe produces: itself, then its splits.
func (r *Recipe) Provides() []string {
	return append([]string{r.Name}, r.SplitNames()...)
}

// Supports reports whether the recipe builds for arch.
func (r *Recipe) Supports(arch string) bool { return contains(r.Arch, arch) }

// Expand replaces ${name}, ${version} and ${release} in s.
func (r *Recipe) Expand(s string) string {
	return strings.NewReplacer(
		"${name}", r.Name,
		"${version}", r.Version,
		"${release}", fmt.Sprint(r.Release),
	).Replace(s)
}

// Extra is one additional source file.
type Extra struct {
	URL    string `toml:"url"`
	SHA256 string `toml:"sha256"`
	Arch   string `toml:"arch"` // only for this architecture; empty means all
	Name   string `toml:"name"` // file name under /build/extra; default: the URL's last element
}

// FileName is the name the file has under /build/extra.
func (e Extra) FileName() string {
	if e.Name != "" {
		return e.Name
	}
	return path.Base(e.URL)
}

// ExtraFor returns the extra files needed when building for arch, with
// ${version} expanded in their URLs.
func (r *Recipe) ExtraFor(arch string) []Extra {
	var out []Extra
	for _, e := range r.Source.Extra {
		if e.Arch == "" || e.Arch == arch {
			e.URL = r.Expand(e.URL)
			out = append(out, e)
		}
	}
	return out
}

// RepoSource returns the repo-relative folder for a "repo:<path>" source:
// Kalpa's own code (daemons/kalpad, compositor, ...), ADR-0014.
func (r *Recipe) RepoSource() (string, bool) {
	return strings.CutPrefix(r.Source.URL, "repo:")
}

// LocalSource returns the folder for a "local:<folder>" source.
func (r *Recipe) LocalSource() (string, bool) {
	return strings.CutPrefix(r.Source.URL, "local:")
}

// SourceURL is source.url with variables expanded.
func (r *Recipe) SourceURL() string { return r.Expand(r.Source.URL) }

// Args is build.configure_args with variables expanded.
func (r *Recipe) Args() []string {
	out := make([]string, len(r.Build.ConfigureArgs))
	for i, a := range r.Build.ConfigureArgs {
		out[i] = r.Expand(a)
	}
	return out
}

// Hash is a sha256 over every file in the recipe folder (recipe.toml,
// patches, scripts and anything they source), so a package records exactly
// which recipe produced it.
func (r *Recipe) Hash() (string, error) {
	var files []string
	err := filepath.WalkDir(r.Dir, func(p string, d fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if (d.Type().IsRegular() || d.Type()&fs.ModeSymlink != 0) && d.Name() != ".DS_Store" {
			rel, err := filepath.Rel(r.Dir, p)
			if err != nil {
				return err
			}
			files = append(files, filepath.ToSlash(rel))
		}
		return nil
	})
	if err != nil {
		return "", err
	}
	sort.Strings(files)
	h := sha256.New()
	for _, f := range files {
		full := filepath.Join(r.Dir, filepath.FromSlash(f))
		if t, err := os.Readlink(full); err == nil {
			fmt.Fprintf(h, "%s\x00-> %s\x00", f, t)
			continue
		}
		fh, err := os.Open(full)
		if err != nil {
			return "", err
		}
		fmt.Fprintf(h, "%s\x00", f)
		_, err = io.Copy(h, fh)
		fh.Close()
		if err != nil {
			return "", err
		}
		h.Write([]byte{0})
	}
	return hex.EncodeToString(h.Sum(nil)), nil
}

// ErrNotFound is returned when a recipe or group name matches nothing.
var ErrNotFound = errors.New("not found")
