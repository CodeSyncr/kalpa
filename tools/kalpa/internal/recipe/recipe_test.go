package recipe

import (
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

const sha = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"

// write creates root/<rel>/recipe.toml with body (and any extra files).
func write(t *testing.T, root, rel, body string, extra ...string) string {
	t.Helper()
	dir := filepath.Join(root, filepath.FromSlash(rel))
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "recipe.toml"), []byte(body), 0o644); err != nil {
		t.Fatal(err)
	}
	for _, f := range extra {
		p := filepath.Join(dir, filepath.FromSlash(f))
		os.MkdirAll(filepath.Dir(p), 0o755)
		if err := os.WriteFile(p, []byte("x\n"), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	return dir
}

func simple(name string, build, runtime []string) string {
	q := func(l []string) string {
		if len(l) == 0 {
			return "[]"
		}
		return `["` + strings.Join(l, `", "`) + `"]`
	}
	return `name = "` + name + `"
version = "1.0"
release = 1
license = ["MIT"]
description = "test"
arch = ["x86_64", "aarch64"]
[source]
url = "https://example.org/` + name + `-${version}.tar.gz"
sha256 = "` + sha + `"
[deps]
build = ` + q(build) + `
runtime = ` + q(runtime) + `
[build]
system = "make"
`
}

func TestLoadSpecExample(t *testing.T) {
	root := t.TempDir()
	// The exact example from CLAUDE.md §6.1, with the hash filled in.
	dir := write(t, root, "graphics/pipewire", `
name        = "pipewire"
version     = "1.2.7"
release     = 1
license     = ["MIT"]
description = "Low-latency audio/video graph"
arch        = ["x86_64", "aarch64"]

[source]
url    = "https://gitlab.freedesktop.org/pipewire/pipewire/-/archive/${version}/pipewire-${version}.tar.gz"
sha256 = "`+sha+`"
patches = []

[deps]
build   = ["meson", "ninja", "pkgconf", "alsa-lib", "dbus", "systemd"]
runtime = ["alsa-lib", "dbus", "systemd-libs"]

[build]
system  = "meson"
configure_args = ["-Dsession-managers=[]", "-Dexamples=disabled"]

[split]
"pipewire-libs" = ["usr/lib/libpipewire-*.so*"]
`)
	r, err := Load(root, dir)
	if err != nil {
		t.Fatal(err)
	}
	if got := r.SourceURL(); got != "https://gitlab.freedesktop.org/pipewire/pipewire/-/archive/1.2.7/pipewire-1.2.7.tar.gz" {
		t.Errorf("url = %s", got)
	}
	if strings.Join(r.Groups, ",") != "graphics" {
		t.Errorf("groups = %v", r.Groups)
	}
	if strings.Join(r.Provides(), ",") != "pipewire,pipewire-libs" {
		t.Errorf("provides = %v", r.Provides())
	}
}

func TestValidateCollectsEveryProblem(t *testing.T) {
	root := t.TempDir()
	dir := write(t, root, "core/bad", `
name = "Bad Name"
version = "1.0-2"
release = 0
license = []
description = ""
arch = ["riscv64"]
colour = "blue"
[source]
url = "http://example.org/x.tar.gz"
sha256 = "<fill>"
patches = ["../evil.patch", "missing.patch"]
[deps]
build = ["ok", "ok"]
[build]
system = "custom"
[split]
"Bad Name" = []
`)
	_, err := Load(root, dir)
	var re *Error
	if !errors.As(err, &re) {
		t.Fatalf("want *Error, got %v", err)
	}
	for _, want := range []string{
		`unknown key "colour"`, "name \"Bad Name\" must match", "version \"1.0-2\"", "release must be",
		"license needs", "description is required", `arch "riscv64"`, "must be https://",
		"source.sha256", `patch "../evil.patch"`, `patch "missing.patch" not found`,
		`deps.build lists "ok" twice`, "build.script is required", "has no file patterns",
	} {
		if !strings.Contains(err.Error(), want) {
			t.Errorf("missing problem %q in:\n%v", want, err)
		}
	}
}

func TestScriptRules(t *testing.T) {
	root := t.TempDir()
	body := strings.Replace(simple("tool", nil, nil), `system = "make"`, `system = "custom"`+"\nscript = \"build.sh\"", 1)
	dir := write(t, root, "core/tool", body, "build.sh")
	if _, err := Load(root, dir); err != nil {
		t.Fatalf("custom with script: %v", err)
	}
	body = strings.Replace(simple("tool2", nil, nil), `system = "make"`, `system = "make"`+"\nscript = \"build.sh\"", 1)
	dir = write(t, root, "core/tool2", body, "build.sh")
	if _, err := Load(root, dir); err == nil || !strings.Contains(err.Error(), "only allowed") {
		t.Fatalf("script with make should fail, got %v", err)
	}
}

func TestNameMustMatchDir(t *testing.T) {
	root := t.TempDir()
	dir := write(t, root, "core/other", simple("thing", nil, nil))
	if _, err := Load(root, dir); err == nil || !strings.Contains(err.Error(), "must match its directory") {
		t.Fatalf("got %v", err)
	}
}

func set(t *testing.T, recipes map[string]string) *Set {
	t.Helper()
	root := t.TempDir()
	for rel, body := range recipes {
		write(t, root, rel, body)
	}
	s, err := LoadAll(root)
	if err != nil {
		t.Fatal(err)
	}
	return s
}

func names(rs []*Recipe) string {
	var n []string
	for _, r := range rs {
		n = append(n, r.Name)
	}
	return strings.Join(n, " ")
}

func TestGroupsSelectAndOrder(t *testing.T) {
	s := set(t, map[string]string{
		"core/toolchain/linux-headers": simple("linux-headers", nil, nil),
		"core/toolchain/binutils":      simple("binutils", []string{"make"}, nil),
		"core/toolchain/gcc":           simple("gcc", []string{"binutils", "linux-headers"}, nil),
		"core/toolchain/glibc":         simple("glibc", []string{"gcc", "linux-headers"}, nil),
		"core/bash":                    simple("bash", []string{"gcc", "glibc"}, []string{"glibc"}),
		"graphics/mesa":                simple("mesa", []string{"meson"}, nil),
	})
	tc, err := s.Select([]string{"@toolchain"})
	if err != nil {
		t.Fatal(err)
	}
	if names(tc) != "binutils gcc glibc linux-headers" {
		t.Errorf("@toolchain = %s", names(tc))
	}
	core, _ := s.Select([]string{"@core"})
	if len(core) != 5 {
		t.Errorf("@core has %d recipes", len(core))
	}
	order, err := s.Order(core, BuildDep)
	if err != nil {
		t.Fatal(err)
	}
	if got := names(order); got != "binutils linux-headers gcc glibc bash" {
		t.Errorf("order = %s", got)
	}
	cl := s.Closure([]*Recipe{s.Recipes["bash"]}, BuildDep)
	if names(cl) != "bash binutils gcc glibc linux-headers" {
		t.Errorf("closure = %s", names(cl))
	}
	if _, err := s.Select([]string{"@nope"}); !errors.Is(err, ErrNotFound) {
		t.Errorf("unknown group: %v", err)
	}
	// make and meson are not recipes yet: external edges.
	var ext []string
	for _, e := range s.Edges(core) {
		if e.External {
			ext = append(ext, e.To)
		}
	}
	if strings.Join(ext, ",") != "make" {
		t.Errorf("external = %v", ext)
	}
}

func TestBuildCycleIsAnError(t *testing.T) {
	s := set(t, map[string]string{
		"core/a": simple("a", []string{"b"}, nil),
		"core/b": simple("b", []string{"c"}, nil),
		"core/c": simple("c", []string{"a"}, nil),
	})
	all, _ := s.Select([]string{"@core"})
	_, err := s.Check(all)
	var ce *CycleError
	if !errors.As(err, &ce) {
		t.Fatalf("want cycle, got %v", err)
	}
	if strings.Join(ce.Path, " ") != "a b c a" {
		t.Errorf("path = %v", ce.Path)
	}
}

func TestRuntimeCycleIsAWarning(t *testing.T) {
	s := set(t, map[string]string{
		"core/a": simple("a", nil, []string{"b"}),
		"core/b": simple("b", nil, []string{"a"}),
	})
	all, _ := s.Select([]string{"@core"})
	warn, err := s.Check(all)
	if err != nil || len(warn) != 1 {
		t.Fatalf("err=%v warnings=%v", err, warn)
	}
}

func TestSplitProvidesResolve(t *testing.T) {
	sd := simple("systemd", nil, nil) + "[split]\n\"systemd-libs\" = [\"usr/lib/libsystemd.so*\"]\n"
	s := set(t, map[string]string{
		"core/systemd": sd,
		"core/dbus":    simple("dbus", []string{"systemd-libs"}, []string{"systemd-libs"}),
	})
	es := s.Edges([]*Recipe{s.Recipes["dbus"]})
	if len(es) != 2 || es[0].To != "systemd" || es[0].External {
		t.Fatalf("edges = %+v", es)
	}
	var b strings.Builder
	all, _ := s.Select([]string{"@core"})
	if err := s.Dot(&b, all, "core"); err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(b.String(), `"dbus" -> "systemd";`) || !strings.Contains(b.String(), `"dbus" -> "systemd" [style=dashed];`) {
		t.Errorf("dot:\n%s", b.String())
	}
}

func TestDuplicatePackageNames(t *testing.T) {
	root := t.TempDir()
	write(t, root, "core/a", simple("a", nil, nil)+"[split]\n\"b\" = [\"usr/lib/*\"]\n")
	write(t, root, "core/b", simple("b", nil, nil))
	if _, err := LoadAll(root); err == nil || !strings.Contains(err.Error(), `package "b" is produced by both`) {
		t.Fatalf("got %v", err)
	}
}

func TestHashCoversPatches(t *testing.T) {
	root := t.TempDir()
	body := strings.Replace(simple("p", nil, nil), `sha256 = "`+sha+`"`, `sha256 = "`+sha+`"`+"\npatches = [\"fix.patch\"]", 1)
	dir := write(t, root, "core/p", body, "patches/fix.patch")
	r, err := Load(root, dir)
	if err != nil {
		t.Fatal(err)
	}
	h1, _ := r.Hash()
	os.WriteFile(filepath.Join(dir, "patches", "fix.patch"), []byte("changed\n"), 0o644)
	h2, _ := r.Hash()
	if h1 == h2 {
		t.Error("hash did not change when a patch changed")
	}
}

func TestExtraSources(t *testing.T) {
	root := t.TempDir()
	body := strings.Replace(simple("rust", nil, nil), "[deps]", `[[source.extra]]
url = "https://example.org/stage0-${version}-x86_64.tar.xz"
sha256 = "`+sha+`"
arch = "x86_64"
[[source.extra]]
url = "https://example.org/common.tar.xz"
sha256 = "`+sha+`"
[deps]`, 1)
	dir := write(t, root, "recipes/core/rust", body)
	r, err := Load(root, dir)
	if err != nil {
		t.Fatal(err)
	}
	if got := r.ExtraFor("x86_64"); len(got) != 2 || got[0].URL != "https://example.org/stage0-1.0-x86_64.tar.xz" {
		t.Errorf("x86_64 extras = %+v", got)
	}
	if got := r.ExtraFor("aarch64"); len(got) != 1 {
		t.Errorf("aarch64 extras = %+v", got)
	}
	bad := strings.Replace(body, `arch = "x86_64"`, `arch = "riscv"`, 1)
	dir = write(t, root, "recipes/core/rust", bad)
	if _, err := Load(root, dir); err == nil || !strings.Contains(err.Error(), "riscv") {
		t.Errorf("bad arch accepted: %v", err)
	}
}

func TestRepoSource(t *testing.T) {
	root := t.TempDir()
	body := strings.Replace(simple("kalpad", nil, nil), `url = "https://example.org/kalpad-${version}.tar.gz"
sha256 = "`+sha+`"`, `url = "repo:daemons/kalpad"`, 1)
	dir := write(t, root, "recipes/core/kalpad", body)
	r, err := Load(root, dir)
	if err != nil {
		t.Fatal(err)
	}
	if p, ok := r.RepoSource(); !ok || p != "daemons/kalpad" {
		t.Errorf("RepoSource = %q, %v", p, ok)
	}
	for _, u := range []string{"repo:../etc", "repo:/abs", "repo:"} {
		dir := write(t, root, "recipes/core/kalpad", strings.Replace(body, "repo:daemons/kalpad", u, 1))
		if _, err := Load(root, dir); err == nil {
			t.Errorf("%s accepted", u)
		}
	}
}
