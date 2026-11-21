// Package config reads kalpa.toml, the repo-wide build and compose policy
// (docs/adr/0005-native-builds.md). Recipes describe one component; this file
// decides how components are built and grouped into images.
package config

import (
	"crypto/sha256"
	"encoding/hex"
	"fmt"
	"io"
	"io/fs"
	"os"
	"path/filepath"
	"sort"
	"strings"

	"github.com/BurntSushi/toml"

	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/recipe"
)

// Config is kalpa.toml.
type Config struct {
	Build   Build               `toml:"build"`
	Sets    map[string][]string `toml:"sets"`
	Compose Compose             `toml:"compose"`

	root string
}

// Build policy.
type Build struct {
	// Host lists recipes ("name" or "@group") built with the build host's
	// tools plus their in-repo deps at /sysroot and /tools (cross builds).
	// Every other recipe builds natively in a root made of our packages.
	Host []string `toml:"host"`
	// HostTools are dependency names host builds take from the build
	// container (make, bison, ...), even when a recipe of that name exists.
	HostTools []string `toml:"host_tools"`
	// Base packages are unpacked into every native build root, on top of a
	// recipe's own build deps: a shell, make, a compiler and so on.
	Base []string `toml:"base"`
	// Inputs maps a recipe name to repo folders it reads besides its own
	// (bound read-only at /build/inputs/<folder> and part of its hash).
	Inputs map[string][]string `toml:"inputs"`
}

// Compose policy.
type Compose struct {
	// Never lists packages or @groups that must not go into an image
	// (build-only tools such as the stage 0 cross compilers).
	Never []string `toml:"never"`
}

// Load reads root/kalpa.toml. A missing file is an empty policy.
func Load(root string) (*Config, error) {
	c := &Config{root: root}
	path := filepath.Join(root, "kalpa.toml")
	md, err := toml.DecodeFile(path, c)
	if os.IsNotExist(err) {
		return c, nil
	}
	if err != nil {
		return nil, fmt.Errorf("%s: %w", path, err)
	}
	if und := md.Undecoded(); len(und) > 0 {
		return nil, fmt.Errorf("%s: unknown key %q", path, und[0].String())
	}
	for name, dirs := range c.Build.Inputs {
		for _, d := range dirs {
			if d != filepath.Base(d) {
				return nil, fmt.Errorf("%s: build.inputs.%s: %q must be a top-level repo folder", path, name, d)
			}
			if fi, err := os.Stat(filepath.Join(root, d)); err != nil || !fi.IsDir() {
				return nil, fmt.Errorf("%s: build.inputs.%s: folder %q not found", path, name, d)
			}
		}
	}
	return c, nil
}

// Matches reports whether r is named by list ("name" or "@group").
func Matches(list []string, r *recipe.Recipe) bool {
	for _, item := range list {
		if g, ok := strings.CutPrefix(item, "@"); ok {
			for _, rg := range r.Groups {
				if rg == g {
					return true
				}
			}
		} else if item == r.Name {
			return true
		}
	}
	return false
}

// HostBuild reports whether r builds with host tools.
func (c *Config) HostBuild(r *recipe.Recipe) bool { return Matches(c.Build.Host, r) }

// InputDirs returns r's extra input folders as absolute paths, sorted.
func (c *Config) InputDirs(r *recipe.Recipe) []string {
	var out []string
	for _, d := range c.Build.Inputs[r.Name] {
		out = append(out, filepath.Join(c.root, d))
	}
	sort.Strings(out)
	return out
}

// RepoDir is the absolute folder of r's repo: source, or "".
func (c *Config) RepoDir(r *recipe.Recipe) string {
	if p, ok := r.RepoSource(); ok {
		return filepath.Join(c.root, p)
	}
	return ""
}

// SkipInRepoSource reports whether a file or folder of a repo: source stays
// out of the build and its hash (build outputs and editor clutter).
func SkipInRepoSource(name string) bool {
	switch name {
	case "target", ".git", "node_modules", ".DS_Store":
		return true
	}
	return false
}

// RecipeHash is r.Hash() extended with its extra inputs and repo: source, so
// a change to a kernel config fragment or to our own code rebuilds it.
func (c *Config) RecipeHash(r *recipe.Recipe) (string, error) {
	h, err := r.Hash()
	if err != nil {
		return "", err
	}
	dirs := c.InputDirs(r)
	if rd := c.RepoDir(r); rd != "" {
		dirs = append(dirs, rd)
	}
	if len(dirs) == 0 {
		return h, nil
	}
	sum := sha256.New()
	io.WriteString(sum, h)
	for _, d := range dirs {
		err := filepath.WalkDir(d, func(p string, e fs.DirEntry, err error) error {
			if err != nil {
				return err
			}
			if SkipInRepoSource(e.Name()) {
				if e.IsDir() {
					return filepath.SkipDir
				}
				return nil
			}
			if !e.Type().IsRegular() {
				return nil
			}
			rel, _ := filepath.Rel(c.root, p)
			fmt.Fprintf(sum, "\x00%s\x00", filepath.ToSlash(rel))
			f, err := os.Open(p)
			if err != nil {
				return err
			}
			defer f.Close()
			_, err = io.Copy(sum, f)
			return err
		})
		if err != nil {
			return "", err
		}
	}
	return hex.EncodeToString(sum.Sum(nil)), nil
}
