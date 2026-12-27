package build

import (
	"archive/tar"
	"bytes"
	"compress/gzip"
	"context"
	"crypto/ed25519"
	"crypto/sha256"
	"encoding/hex"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/builder"
	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/recipe"
	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/repo"
	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/sandbox"
	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/sign"
	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/source"
)

// fakeSandbox "runs" make: on the install step it copies the source tree's
// files into DESTDIR, the way `make install` would.
type fakeSandbox struct {
	specs []sandbox.Spec
}

func (f *fakeSandbox) Name() string { return "fake" }

func (f *fakeSandbox) Run(_ context.Context, s sandbox.Spec) error {
	f.specs = append(f.specs, s)
	host := map[string]string{}
	for _, b := range s.Binds {
		host[b.Dst] = b.Src
	}
	if strings.Join(s.Args, " ") == "make DESTDIR=/out PREFIX=/usr install" {
		files := map[string]string{
			"usr/bin/hello":              "#!/bin/sh\n",
			"usr/lib/libhello.so.1":      "lib",
			"usr/include/hello.h":        "int hello(void);\n",
			"usr/share/man/man1/hello.1": ".TH HELLO 1\n",
		}
		for p, body := range files {
			full := filepath.Join(host[builder.DestDir], p)
			os.MkdirAll(filepath.Dir(full), 0o755)
			if err := os.WriteFile(full, []byte(body), 0o644); err != nil {
				return err
			}
		}
		os.MkdirAll(filepath.Join(host[builder.DestDir], "var/lib/hello"), 0o755)
	}
	return nil
}

func srcTarball(t *testing.T) (string, string) {
	var buf bytes.Buffer
	gz := gzip.NewWriter(&buf)
	tw := tar.NewWriter(gz)
	body := []byte("all:\n")
	tw.WriteHeader(&tar.Header{Name: "hello-1.0/Makefile", Mode: 0o644, Size: int64(len(body)), Typeflag: tar.TypeReg})
	tw.Write(body)
	tw.Close()
	gz.Close()
	p := filepath.Join(t.TempDir(), "hello-1.0.tar.gz")
	os.WriteFile(p, buf.Bytes(), 0o644)
	sum := sha256.Sum256(buf.Bytes())
	return p, hex.EncodeToString(sum[:])
}

func recipeSet(t *testing.T, recipes map[string]string) *recipe.Set {
	t.Helper()
	root := t.TempDir()
	for name, body := range recipes {
		dir := filepath.Join(root, "core", name)
		os.MkdirAll(dir, 0o755)
		os.WriteFile(filepath.Join(dir, "recipe.toml"), []byte(body), 0o644)
	}
	s, err := recipe.LoadAll(root)
	if err != nil {
		t.Fatal(err)
	}
	return s
}

func helloRecipe(name, url, sha, buildDeps string) string {
	return `name = "` + name + `"
version = "1.0"
release = 1
license = ["MIT"]
description = "hello"
arch = ["x86_64", "aarch64"]
[source]
url = "file://` + url + `"
sha256 = "` + sha + `"
[deps]
build = [` + buildDeps + `]
runtime = ["glibc"]
[build]
system = "make"
[split]
"` + name + `-dev" = ["usr/include", "usr/lib/*.so"]
"` + name + `-doc" = ["usr/share/man"]
`
}

func options(t *testing.T, sb sandbox.Sandbox, pkgDir string) Options {
	return Options{
		Arch: "x86_64", PkgDir: pkgDir, WorkDir: t.TempDir(),
		Cache:   &source.Cache{Dir: t.TempDir()},
		Signer:  sign.NewSigner(ed25519.NewKeyFromSeed(bytes.Repeat([]byte{1}, 32))),
		Sandbox: sb, Jobs: 4, HostTools: true,
	}
}

func TestBuildIsReproducibleAndSplit(t *testing.T) {
	t.Setenv("SOURCE_DATE_EPOCH", "1700000000")
	url, sha := srcTarball(t)
	set := recipeSet(t, map[string]string{"hello": helloRecipe("hello", url, sha, "")})
	r := set.Recipes["hello"]

	var runs [][]string
	for i := 0; i < 2; i++ {
		sb := &fakeSandbox{}
		files, err := Recipe(context.Background(), set, r, options(t, sb, t.TempDir()))
		if err != nil {
			t.Fatal(err)
		}
		var sums []string
		for _, f := range files {
			s, _ := repo.FileSHA256(f)
			sums = append(sums, filepath.Base(f)+" "+s)
		}
		runs = append(runs, sums)
		for _, s := range sb.specs {
			if s.Network {
				t.Errorf("make step ran with network: %v", s.Args)
			}
			if s.Root != "" {
				t.Errorf("host-tools build used a sysroot")
			}
		}
		if i == 0 {
			byName := map[string]*repo.Package{}
			for _, f := range files {
				p, err := repo.Open(f)
				if err != nil {
					t.Fatal(err)
				}
				byName[p.Meta.Name] = p
			}
			ents := func(n string) string { e, _ := byName[n].Entries(); return strings.Join(e, " ") }
			if got := ents("hello"); got != "usr/ usr/bin/ usr/bin/hello usr/lib/ usr/lib/libhello.so.1 var/ var/lib/ var/lib/hello/" {
				t.Errorf("hello = %s", got)
			}
			if got := ents("hello-dev"); got != "usr/ usr/include/ usr/include/hello.h" {
				t.Errorf("hello-dev = %s", got)
			}
			if got := ents("hello-doc"); !strings.Contains(got, "usr/share/man/man1/hello.1") {
				t.Errorf("hello-doc = %s", got)
			}
			if d := strings.Join(byName["hello"].Meta.Depends, ","); d != "glibc,hello-dev,hello-doc" {
				t.Errorf("main depends = %s", d)
			}
			if byName["hello"].Meta.SourceDateEpoch != 1700000000 {
				t.Errorf("epoch not recorded")
			}
		}
	}
	if strings.Join(runs[0], "\n") != strings.Join(runs[1], "\n") {
		t.Fatalf("two builds differ:\n%s\n---\n%s", strings.Join(runs[0], "\n"), strings.Join(runs[1], "\n"))
	}
}

func TestSplitMatchingNothingFails(t *testing.T) {
	url, sha := srcTarball(t)
	body := strings.Replace(helloRecipe("hello", url, sha, ""), `["usr/share/man"]`, `["usr/share/mna"]`, 1)
	set := recipeSet(t, map[string]string{"hello": body})
	t.Setenv("SOURCE_DATE_EPOCH", "1")
	_, err := Recipe(context.Background(), set, set.Recipes["hello"], options(t, &fakeSandbox{}, t.TempDir()))
	if err == nil || !strings.Contains(err.Error(), `"hello-doc" matched no files`) {
		t.Fatalf("got %v", err)
	}
}

func TestSysrootFromBuildDeps(t *testing.T) {
	t.Setenv("SOURCE_DATE_EPOCH", "1700000000")
	url, sha := srcTarball(t)
	set := recipeSet(t, map[string]string{
		"hello": helloRecipe("hello", url, sha, ""),
		"world": helloRecipe("world", url, sha, `"hello-dev"`),
	})
	pkgDir := t.TempDir()
	o := options(t, &fakeSandbox{}, pkgDir)
	// world's build dep has no package yet.
	o.HostTools = false
	if _, err := Recipe(context.Background(), set, set.Recipes["world"], o); err == nil || !strings.Contains(err.Error(), "no package for it") {
		t.Fatalf("got %v", err)
	}
	o.HostTools = true
	if _, err := Recipe(context.Background(), set, set.Recipes["hello"], o); err != nil {
		t.Fatal(err)
	}
	// hello-dev inherits hello's runtime dep on glibc, which has no package:
	// the sysroot resolves dependencies transitively and refuses.
	o.HostTools = false
	if _, err := Recipe(context.Background(), set, set.Recipes["world"], o); err == nil || !strings.Contains(err.Error(), `needs "glibc"`) {
		t.Fatalf("want missing glibc, got %v", err)
	}
	// Provide glibc, then the build goes through.
	gl := repo.Meta{Name: "glibc", Version: "2.0", Release: 1, Arch: "x86_64", License: []string{"LGPL"}, Description: "c library", SourceDateEpoch: 1}
	empty := t.TempDir()
	os.MkdirAll(filepath.Join(empty, "usr/lib"), 0o755)
	os.WriteFile(filepath.Join(empty, "usr/lib/libc.so.6"), []byte("libc"), 0o755)
	paths, _ := repo.Collect(empty)
	if _, err := repo.Write(pkgDir, empty, paths, gl, o.Signer); err != nil {
		t.Fatal(err)
	}
	sb := &fakeSandbox{}
	// With --resume too: the failures above left a work folder with no sysroot
	// in it, which mustn't be resumed in.
	o.Sandbox, o.KeepWork, o.Resume = sb, true, true
	if _, err := Recipe(context.Background(), set, set.Recipes["world"], o); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(filepath.Join(sb.specs[0].Root, "usr/lib/libc.so.6")); err != nil {
		t.Error("transitive dep glibc not unpacked into the sysroot")
	}
	root := sb.specs[0].Root
	if root == "" {
		t.Fatal("no sysroot used")
	}
	if _, err := os.Stat(filepath.Join(root, "usr/include/hello.h")); err != nil {
		t.Error("hello-dev not unpacked into the sysroot")
	}
	if _, err := os.Stat(filepath.Join(root, "usr/bin/hello")); err == nil {
		t.Error("main hello package unpacked although only hello-dev was asked for")
	}
	if _, err := os.Stat(filepath.Join(root, "build/src")); err != nil {
		t.Error("mount point /build/src missing in sysroot")
	}
}
