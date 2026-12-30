//go:build ignore

// gen writes parts.json, the list on the page of everything Kalpa is made of,
// from the recipes: `go generate ./site` after adding or updating one. The
// desktop comes first and the compiler last. It reads only the few plain lines of
// a recipe that the page shows.
package main

import (
	"encoding/json"
	"io/fs"
	"log"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"sort"
	"strings"
)

type part struct {
	Name    string `json:"name"`
	Version string `json:"version"`
	What    string `json:"what"`
	License string `json:"license"`
	Path    string `json:"path"`
	group   int
	needs   []string
}

var (
	field  = regexp.MustCompile(`(?m)^(name|version|description)\s*=\s*"((?:[^"\\]|\\.)*)"`)
	list   = regexp.MustCompile(`(?m)^license\s*=\s*\[([^\]]*)\]`)
	quoted = regexp.MustCompile(`"((?:[^"\\]|\\.)*)"`)
	deps   = regexp.MustCompile(`(?ms)^\[deps\]\s*$(.*?)(?:^\[|\z)`)
	split  = regexp.MustCompile(`(?m)^\[+split\.?"?([A-Za-z0-9+._-]*)"?\]+`)
	refs   = regexp.MustCompile(`,? ?\(?ADR-[A-Z]?\d+(?:, ADR-[A-Z]?\d+)*\)?`)
	hidden = regexp.MustCompile(` ?\([^()]*Anuvad[^()]*\)`)
	limit  = regexp.MustCompile(`[<>=:@ ]`)
)

// From the compiler up. The page lists them the other way round.
var groups = []string{"core/toolchain", "core", "libs", "graphics", "media", "toolkits", "web", "compat", "gaming", "desktop"}

func main() {
	root := "../../recipes"
	parts := map[string]*part{}
	owner := map[string]string{}
	err := filepath.WalkDir(root, func(p string, d fs.DirEntry, err error) error {
		if err == nil && p == filepath.Join(root, "test") {
			return fs.SkipDir // programs for our tests, not parts of Kalpa
		}
		if err == nil && d.IsDir() && strings.HasPrefix(d.Name(), "anuvad") {
			return fs.SkipDir // its source isn't published, so there is no recipe to link to
		}
		if err != nil || d.Name() != "recipe.toml" {
			return err
		}
		b, err := os.ReadFile(p)
		if err != nil {
			return err
		}
		top, _, _ := strings.Cut(string(b), "\n[")
		x := &part{group: len(groups)}
		for _, m := range field.FindAllStringSubmatch(top, -1) {
			v := strings.ReplaceAll(m[2], `\"`, `"`)
			switch m[1] {
			case "name":
				x.Name = v
			case "version":
				x.Version = v
			case "description":
				v = refs.ReplaceAllString(hidden.ReplaceAllString(v, ""), "")
				x.What = strings.TrimSuffix(strings.TrimRight(v, " ;,"), ".")
				if strings.Count(x.What, "(") > strings.Count(x.What, ")") {
					x.What += ")" // it went with the reference
				}
			}
		}
		if m := list.FindStringSubmatch(top); m != nil {
			var all []string
			for _, q := range quoted.FindAllStringSubmatch(m[1], -1) {
				all = append(all, strings.TrimPrefix(q[1], "LicenseRef-"))
			}
			x.License = strings.Join(all, ", ")
		}
		if m := deps.FindStringSubmatch(string(b)); m != nil {
			for _, q := range quoted.FindAllStringSubmatch(m[1], -1) {
				x.needs = append(x.needs, limit.Split(q[1], 2)[0])
			}
		}
		for _, m := range split.FindAllStringSubmatch(string(b), -1) {
			owner[m[1]] = x.Name
		}
		rel, _ := filepath.Rel(root, filepath.Dir(p))
		x.Path = filepath.ToSlash(rel)
		for i, g := range groups {
			if strings.HasPrefix(x.Path+"/", g+"/") {
				x.group = i
				break
			}
		}
		if x.Name == "" || x.Version == "" {
			log.Fatalf("%s: no name or version", p)
		}
		parts[x.Name] = x
		return nil
	})
	if err != nil {
		log.Fatal(err)
	}

	names := make([]string, 0, len(parts))
	for n := range parts {
		names = append(names, n)
	}
	sort.Slice(names, func(i, j int) bool {
		a, b := parts[names[i]], parts[names[j]]
		if a.group != b.group {
			return a.group < b.group
		}
		return a.Name < b.Name
	})
	// Each part after the ones it needs, as far as the recipes' circles allow.
	var out []*part
	seen := map[string]bool{}
	var visit func(string)
	visit = func(n string) {
		x := parts[n]
		if x == nil || seen[n] {
			return
		}
		seen[n] = true
		needs := append([]string(nil), x.needs...)
		sort.Strings(needs)
		for _, d := range needs {
			if o := owner[d]; o != "" {
				d = o
			}
			visit(d)
		}
		out = append(out, x)
	}
	for _, n := range names {
		visit(n)
	}
	slices.Reverse(out)

	f, err := os.Create("parts.json")
	if err != nil {
		log.Fatal(err)
	}
	e := json.NewEncoder(f)
	e.SetEscapeHTML(false)
	e.SetIndent("", " ")
	if err := e.Encode(out); err != nil {
		log.Fatal(err)
	}
	if err := f.Close(); err != nil {
		log.Fatal(err)
	}
	log.Printf("%d parts, %s to %s", len(out), out[0].Name, out[len(out)-1].Name)
}
