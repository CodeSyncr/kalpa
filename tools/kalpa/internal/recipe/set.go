package recipe

import (
	"errors"
	"fmt"
	"io"
	"io/fs"
	"path/filepath"
	"sort"
	"strings"
)

// Set is every recipe under one recipes/ directory.
type Set struct {
	Root     string
	Recipes  map[string]*Recipe // by recipe name
	provider map[string]string  // package name (incl. splits) -> recipe name

	// Policy (kalpa.toml): which recipes build with the build host's tools,
	// and which dependency names those recipes take from the host.
	hostBuild func(*Recipe) bool
	hostTools map[string]bool
}

// SetHostPolicy tells the set which recipes are host (cross) builds and which
// package names such builds take from the build host rather than the repo.
func (s *Set) SetHostPolicy(hostBuild func(*Recipe) bool, hostTools []string) {
	s.hostBuild = hostBuild
	s.hostTools = map[string]bool{}
	for _, t := range hostTools {
		s.hostTools[t] = true
	}
}

// FromHost reports whether r's dependency on pkg is met by the build host.
func (s *Set) FromHost(r *Recipe, pkg string) bool {
	return s.hostBuild != nil && s.hostBuild(r) && s.hostTools[pkg]
}

// LoadAll walks root and loads every recipe.toml. All errors are collected and
// returned together, so one run shows every broken recipe.
func LoadAll(root string) (*Set, error) {
	s := &Set{Root: root, Recipes: map[string]*Recipe{}, provider: map[string]string{}}
	var errs []error
	err := filepath.WalkDir(root, func(p string, d fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if d.IsDir() && d.Name() == "patches" {
			return filepath.SkipDir
		}
		if d.IsDir() || d.Name() != "recipe.toml" {
			return nil
		}
		r, err := Load(root, filepath.Dir(p))
		if err != nil {
			errs = append(errs, err)
			return nil
		}
		if other, ok := s.Recipes[r.Name]; ok {
			errs = append(errs, fmt.Errorf("recipe %q is defined twice: %s and %s", r.Name, other.Dir, r.Dir))
			return nil
		}
		s.Recipes[r.Name] = r
		return nil
	})
	if err != nil {
		return nil, err
	}
	for _, name := range s.Names() {
		for _, pkg := range s.Recipes[name].Provides() {
			if owner, ok := s.provider[pkg]; ok {
				errs = append(errs, fmt.Errorf("package %q is produced by both %q and %q", pkg, owner, name))
				continue
			}
			s.provider[pkg] = name
		}
	}
	if len(errs) > 0 {
		return nil, errors.Join(errs...)
	}
	return s, nil
}

// Names returns all recipe names, sorted.
func (s *Set) Names() []string {
	out := make([]string, 0, len(s.Recipes))
	for n := range s.Recipes {
		out = append(out, n)
	}
	sort.Strings(out)
	return out
}

// Provider returns the recipe that produces package pkg.
func (s *Set) Provider(pkg string) (*Recipe, bool) {
	name, ok := s.provider[pkg]
	if !ok {
		return nil, false
	}
	return s.Recipes[name], true
}

// Select resolves targets ("name" or "@group") to recipes, sorted by name.
func (s *Set) Select(targets []string) ([]*Recipe, error) {
	picked := map[string]*Recipe{}
	for _, t := range targets {
		if g, ok := strings.CutPrefix(t, "@"); ok {
			n := 0
			for _, r := range s.Recipes {
				if contains(r.Groups, g) {
					picked[r.Name] = r
					n++
				}
			}
			if n == 0 {
				return nil, fmt.Errorf("group @%s: %w (no recipes under a %q folder)", g, ErrNotFound, g)
			}
			continue
		}
		r, ok := s.Recipes[t]
		if !ok {
			if p, ok := s.Provider(t); ok {
				r = p
			} else {
				return nil, fmt.Errorf("recipe %q: %w", t, ErrNotFound)
			}
		}
		picked[r.Name] = r
	}
	out := make([]*Recipe, 0, len(picked))
	for _, r := range picked {
		out = append(out, r)
	}
	sort.Slice(out, func(i, j int) bool { return out[i].Name < out[j].Name })
	return out, nil
}

// Edge kinds.
const (
	BuildDep   = "build"
	RuntimeDep = "runtime"
)

// Edge is one dependency from a recipe to a package.
type Edge struct {
	From, To string // recipe names; To is the package name when External
	Kind     string
	External bool // no recipe in the set produces it (a host tool for now)
}

// Edges returns the dependency edges of the given recipes. A dependency on a
// recipe's own split package is ignored.
func (s *Set) Edges(rs []*Recipe) []Edge {
	var out []Edge
	for _, r := range rs {
		for _, kind := range []string{BuildDep, RuntimeDep} {
			deps := r.Deps.Build
			if kind == RuntimeDep {
				deps = r.Deps.Runtime
			}
			for _, d := range deps {
				p, ok := s.Provider(d)
				switch {
				case !ok || (kind == BuildDep && s.FromHost(r, d)):
					out = append(out, Edge{From: r.Name, To: d, Kind: kind, External: true})
				case p.Name != r.Name:
					out = append(out, Edge{From: r.Name, To: p.Name, Kind: kind})
				}
			}
		}
	}
	return out
}

// Closure returns rs plus every in-repo recipe they need, following the
// given edge kinds transitively.
func (s *Set) Closure(rs []*Recipe, kinds ...string) []*Recipe {
	want := map[string]bool{}
	for _, k := range kinds {
		want[k] = true
	}
	seen := map[string]*Recipe{}
	queue := append([]*Recipe{}, rs...)
	for len(queue) > 0 {
		r := queue[0]
		queue = queue[1:]
		if seen[r.Name] != nil {
			continue
		}
		seen[r.Name] = r
		for _, e := range s.Edges([]*Recipe{r}) {
			if !e.External && want[e.Kind] {
				queue = append(queue, s.Recipes[e.To])
			}
		}
	}
	out := make([]*Recipe, 0, len(seen))
	for _, r := range seen {
		out = append(out, r)
	}
	sort.Slice(out, func(i, j int) bool { return out[i].Name < out[j].Name })
	return out
}

// CycleError reports a dependency cycle.
type CycleError struct {
	Kind string
	Path []string // first and last element are the same recipe
}

func (e *CycleError) Error() string {
	return fmt.Sprintf("%s dependency cycle: %s", e.Kind, strings.Join(e.Path, " -> "))
}

// Order returns rs in dependency order (dependencies first), following only
// edges of the given kinds whose both ends are in rs. Ties are broken by name
// so the order is stable. It fails with *CycleError on a cycle.
func (s *Set) Order(rs []*Recipe, kinds ...string) ([]*Recipe, error) {
	in := map[string]*Recipe{}
	for _, r := range rs {
		in[r.Name] = r
	}
	want := map[string]bool{}
	for _, k := range kinds {
		want[k] = true
	}
	adj := map[string][]string{}
	for _, e := range s.Edges(rs) {
		if !e.External && want[e.Kind] && in[e.To] != nil {
			adj[e.From] = append(adj[e.From], e.To)
		}
	}
	for k := range adj {
		sort.Strings(adj[k])
	}
	names := make([]string, 0, len(in))
	for n := range in {
		names = append(names, n)
	}
	sort.Strings(names)

	const (
		white = iota
		grey
		black
	)
	color := map[string]int{}
	var stack, out []string
	var visit func(string) error
	visit = func(n string) error {
		switch color[n] {
		case grey:
			i := len(stack) - 1
			for stack[i] != n {
				i--
			}
			path := append(append([]string{}, stack[i:]...), n)
			return &CycleError{Kind: strings.Join(kinds, "+"), Path: path}
		case black:
			return nil
		}
		color[n] = grey
		stack = append(stack, n)
		for _, m := range adj[n] {
			if err := visit(m); err != nil {
				return err
			}
		}
		stack = stack[:len(stack)-1]
		color[n] = black
		out = append(out, n)
		return nil
	}
	for _, n := range names {
		if err := visit(n); err != nil {
			return nil, err
		}
	}
	res := make([]*Recipe, len(out))
	for i, n := range out {
		res[i] = in[n]
	}
	return res, nil
}

// Check validates the graph for rs: build dependencies must form a DAG.
// Runtime cycles are returned separately as warnings.
func (s *Set) Check(rs []*Recipe) (warnings []error, err error) {
	if _, err := s.Order(rs, BuildDep); err != nil {
		return nil, err
	}
	if _, err := s.Order(rs, BuildDep, RuntimeDep); err != nil {
		warnings = append(warnings, err)
	}
	return warnings, nil
}

// Dot writes rs and their dependencies as a Graphviz digraph. Build edges are
// solid, runtime edges dashed, and packages no recipe produces are dashed grey boxes.
func (s *Set) Dot(w io.Writer, rs []*Recipe, title string) error {
	var b strings.Builder
	fmt.Fprintf(&b, "digraph %q {\n", title)
	b.WriteString("  rankdir=LR;\n  node [shape=box, style=rounded, fontname=\"Inter\"];\n")
	in := map[string]bool{}
	for _, r := range rs {
		in[r.Name] = true
		fmt.Fprintf(&b, "  %q [label=\"%s\\n%s-%d\"];\n", r.Name, r.Name, r.Version, r.Release)
	}
	ext := map[string]bool{}
	for _, e := range s.Edges(rs) {
		if e.External && !ext[e.To] {
			ext[e.To] = true
			fmt.Fprintf(&b, "  %q [shape=box, style=\"dashed\", color=grey50, fontcolor=grey40];\n", e.To)
		}
		if !e.External && !in[e.To] {
			in[e.To] = true
			r := s.Recipes[e.To]
			fmt.Fprintf(&b, "  %q [label=\"%s\\n%s-%d\", color=grey60];\n", r.Name, r.Name, r.Version, r.Release)
		}
		style := ""
		if e.Kind == RuntimeDep {
			style = " [style=dashed]"
		}
		fmt.Fprintf(&b, "  %q -> %q%s;\n", e.From, e.To, style)
	}
	b.WriteString("}\n")
	_, err := w.Write([]byte(b.String()))
	return err
}
