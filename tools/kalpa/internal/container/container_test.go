package container

import (
	"archive/tar"
	"bytes"
	"crypto/ed25519"
	"encoding/json"
	"io"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/klauspost/compress/zstd"

	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/repo"
	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/sign"
)

var signer = sign.NewSigner(ed25519.NewKeyFromSeed(bytes.Repeat([]byte{7}, 32)))

func pack(t *testing.T, dir, name string, release int, depends []string, files map[string]string) {
	t.Helper()
	root := t.TempDir()
	for p, body := range files {
		at := filepath.Join(root, p)
		os.MkdirAll(filepath.Dir(at), 0o755)
		mode := os.FileMode(0o644)
		if strings.Contains(p, "bin/") {
			mode = 0o755 | os.ModeSetuid
		}
		os.WriteFile(at, []byte(body), 0o644)
		if err := os.Chmod(at, mode); err != nil {
			t.Fatal(err)
		}
	}
	paths, err := repo.Collect(root)
	if err != nil {
		t.Fatal(err)
	}
	m := repo.Meta{Name: name, Version: "1.0", Release: release, Arch: "x86_64", License: []string{"MIT"}, Depends: depends, SourceDateEpoch: 1700000000 + int64(release)}
	if _, err := repo.Write(dir, root, paths, m, signer); err != nil {
		t.Fatal(err)
	}
}

const def = `name = "game"
version = "1"
arch = "x86_64"
description = "test"
packages = ["wine"]
drop = ["usr/share/man", "usr/lib/*.a"]
list_at = "usr/share/game/packages.json"
[links]
lib64 = "usr/lib"
[files]
"etc/hosts" = ""
`

func setup(t *testing.T, body string) Options {
	t.Helper()
	d := t.TempDir()
	pkgs := filepath.Join(d, "pkgs")
	pack(t, pkgs, "wine", 1, []string{"libc"}, map[string]string{"opt/wine": "wine", "usr/share/man/wine.1": "man"})
	pack(t, pkgs, "libc", 1, nil, map[string]string{"usr/lib/libc.so": "c", "usr/lib/libc.a": "a", "etc/hosts": "from the package", "usr/bin/su": "su"})
	pack(t, pkgs, "other", 1, nil, map[string]string{"usr/lib/other": "no"})
	file := filepath.Join(d, "game.toml")
	os.WriteFile(file, []byte(body), 0o644)
	df, err := Load(file)
	if err != nil {
		t.Fatal(err)
	}
	return Options{Def: df, PkgDir: pkgs, WorkDir: filepath.Join(d, "work"), OutDir: filepath.Join(d, "oci"), Verifier: signer.Public(), Update: true, Log: io.Discard}
}

// layer follows the image from its index, as a container tool would.
func layer(t *testing.T, dir string) map[string]*tar.Header {
	t.Helper()
	read := func(digest string, v any) []byte {
		b, err := os.ReadFile(filepath.Join(dir, "blobs/sha256", strings.TrimPrefix(digest, "sha256:")))
		if err != nil {
			t.Fatal(err)
		}
		if v != nil {
			if err := json.Unmarshal(b, v); err != nil {
				t.Fatal(err)
			}
		}
		return b
	}
	var ix struct{ Manifests []descriptor }
	b, _ := os.ReadFile(filepath.Join(dir, "index.json"))
	if err := json.Unmarshal(b, &ix); err != nil || len(ix.Manifests) != 1 {
		t.Fatalf("index: %v %s", err, b)
	}
	var m struct{ Layers []descriptor }
	read(ix.Manifests[0].Digest, &m)
	z, err := zstd.NewReader(bytes.NewReader(read(m.Layers[0].Digest, nil)))
	if err != nil {
		t.Fatal(err)
	}
	defer z.Close()
	out := map[string]*tar.Header{}
	for tr := tar.NewReader(z); ; {
		h, err := tr.Next()
		if err == io.EOF {
			return out
		}
		if err != nil {
			t.Fatal(err)
		}
		out[strings.TrimSuffix(h.Name, "/")] = h
	}
}

func TestSameLockSameImage(t *testing.T) {
	o := setup(t, def)
	a, err := Run(o)
	if err != nil {
		t.Fatal(err)
	}
	// Newer packages don't matter until someone asks for them.
	pack(t, o.PkgDir, "libc", 2, nil, map[string]string{"usr/lib/libc.so": "newer", "usr/lib/libc.a": "a"})
	o.Update = false
	b, err := Run(o)
	if err != nil {
		t.Fatal(err)
	}
	if a.Digest != b.Digest || a.Version != b.Version || a.Packages != 2 {
		t.Errorf("%+v and %+v differ", a, b)
	}
	o.Update = true
	c, err := Run(o)
	if err != nil {
		t.Fatal(err)
	}
	if c.Digest == a.Digest || c.Version == a.Version {
		t.Error("a newer package gave the same image")
	}
}

func TestWhatIsInside(t *testing.T) {
	o := setup(t, def)
	if _, err := Run(o); err != nil {
		t.Fatal(err)
	}
	l := layer(t, o.OutDir)
	for _, p := range []string{"usr/share/man", "usr/lib/libc.a", "usr/lib/other"} {
		if l[p] != nil {
			t.Errorf("%s is in the image", p)
		}
	}
	for _, p := range []string{"opt/wine", "usr/lib/libc.so", "usr/share/game/packages.json"} {
		if l[p] == nil {
			t.Errorf("%s isn't in the image", p)
		}
	}
	if h := l["etc/hosts"]; h == nil || h.Size != 0 {
		t.Error("the definition's file didn't replace the package's")
	}
	if h := l["lib64"]; h == nil || h.Linkname != "usr/lib" {
		t.Error("no lib64 link")
	}
	if h := l["usr/bin/su"]; h == nil || h.Mode&0o7000 != 0 {
		t.Error("a program in the image runs as another user")
	}
}

func TestInstall(t *testing.T) {
	o := setup(t, def)
	r, err := Run(o)
	if err != nil {
		t.Fatal(err)
	}
	dst := filepath.Join(t.TempDir(), "game")
	if err := Install(o.OutDir, dst); err != nil {
		t.Fatal(err)
	}
	if b, _ := os.ReadFile(filepath.Join(dst, "version")); string(b) != r.Version+"\n" {
		t.Errorf("version %q, want %q", b, r.Version)
	}
	if b, _ := os.ReadFile(filepath.Join(dst, "rootfs/opt/wine")); string(b) != "wine" {
		t.Errorf("opt/wine is %q", b)
	}
	// One changed byte anywhere is noticed.
	blobs, _ := filepath.Glob(filepath.Join(o.OutDir, "blobs/sha256/*"))
	for _, f := range blobs {
		b, _ := os.ReadFile(f)
		b[len(b)/2] ^= 1
		os.WriteFile(f, b, 0o644)
	}
	if err := Install(o.OutDir, t.TempDir()); err == nil || !strings.Contains(err.Error(), "changed") {
		t.Errorf("a changed image was installed: %v", err)
	}
}

func TestWhatIsRefused(t *testing.T) {
	fails := func(o Options, want string) {
		t.Helper()
		if _, err := Run(o); err == nil || !strings.Contains(err.Error(), want) {
			t.Errorf("got %v, want an error with %q", err, want)
		}
	}
	o := setup(t, def)
	o.Update = false
	fails(o, "--update")

	fails(setup(t, strings.Replace(def, "usr/lib/*.a", "usr/nothing", 1)), "matches nothing")
	fails(setup(t, strings.Replace(def, `["wine"]`, `["wine", "gone"]`, 1)), `"gone"`)

	// Same name and version, other contents
	o = setup(t, def)
	if _, err := Run(o); err != nil {
		t.Fatal(err)
	}
	o.Update = false
	pack(t, o.PkgDir, "libc", 1, nil, map[string]string{"usr/lib/libc.so": "changed", "usr/lib/libc.a": "a"})
	fails(o, "isn't the one")

	// The definition moved on without its lock
	o = setup(t, def)
	if _, err := Run(o); err != nil {
		t.Fatal(err)
	}
	o.Update, o.Def.Packages = false, []string{"wine", "other"}
	fails(o, "run again with --update")
	o.Def.Packages = []string{"libc"}
	fails(o, "nothing needs")

	o = setup(t, def)
	pack(t, o.PkgDir, "wine", 2, []string{"libc"}, map[string]string{"usr/lib/libc.so": "mine"})
	fails(o, "in both")

	o = setup(t, def)
	o.Verifier = sign.NewSigner(ed25519.NewKeyFromSeed(bytes.Repeat([]byte{8}, 32))).Public()
	fails(o, "key")
}

func TestPathsStayInside(t *testing.T) {
	for _, bad := range []string{"/etc", "../x", "a/../../b", ""} {
		f := filepath.Join(t.TempDir(), "x.toml")
		os.WriteFile(f, []byte(strings.Replace(def, "usr/share/man", bad, 1)), 0o644)
		if _, err := Load(f); err == nil {
			t.Errorf("%q was accepted", bad)
		}
	}
}
