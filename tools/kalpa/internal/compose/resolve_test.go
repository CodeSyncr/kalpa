package compose

import (
	"bytes"
	"crypto/ed25519"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/config"
	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/image"
	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/recipe"
	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/repo"
	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/sign"
)

// A dependency that isn't built and that no recipe here builds (a part kept
// in a private repository) is left out of the image. One that a recipe here
// builds, or a package the image itself lists, has to be built.
func TestResolveLeavesOutDepsNoRecipeBuilds(t *testing.T) {
	recipes := t.TempDir()
	for name, runtime := range map[string]string{
		"desk": `["lib", "private-part"]`, "lib": "[]", "app": `["unbuilt"]`, "unbuilt": "[]",
	} {
		dir := filepath.Join(recipes, "test", name)
		os.MkdirAll(dir, 0o755)
		body := `name = "` + name + `"
version = "1.0"
release = 1
license = ["MIT"]
description = "test"
arch = ["x86_64"]
[source]
url = "https://example.org/` + name + `-${version}.tar.gz"
sha256 = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
[deps]
build = []
runtime = ` + runtime + `
[build]
system = "make"
`
		if err := os.WriteFile(filepath.Join(dir, "recipe.toml"), []byte(body), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	set, err := recipe.LoadAll(recipes)
	if err != nil {
		t.Fatal(err)
	}

	signer := sign.NewSigner(ed25519.NewKeyFromSeed(bytes.Repeat([]byte{7}, 32)))
	pkgs := t.TempDir()
	for name, deps := range map[string][]string{"desk": {"lib", "private-part"}, "lib": nil, "app": {"unbuilt"}} {
		root := t.TempDir()
		os.MkdirAll(filepath.Join(root, "usr/share", name), 0o755)
		os.WriteFile(filepath.Join(root, "usr/share", name, "file"), []byte(name), 0o644)
		paths, err := repo.Collect(root)
		if err != nil {
			t.Fatal(err)
		}
		meta := repo.Meta{Name: name, Version: "1.0", Release: 1, Arch: "x86_64", License: []string{"MIT"},
			Description: "test", Depends: deps, Recipe: name, SourceDateEpoch: 1700000000}
		if _, err := repo.Write(pkgs, root, paths, meta, signer); err != nil {
			t.Fatal(err)
		}
	}

	resolve := func(packages ...string) ([]string, string, error) {
		var log bytes.Buffer
		im := &image.Image{Name: "test", Arch: "x86_64", Packages: packages}
		im.Kernel.Recipe = "lib"
		o := &Options{Image: im, Set: set, Config: &config.Config{}, PkgDir: pkgs, Verifier: signer.Public(), Log: &log}
		got, err := o.resolve()
		var names []string
		for _, p := range got {
			names = append(names, p.Meta.Name)
		}
		return names, log.String(), err
	}

	names, log, err := resolve("desk")
	if err != nil {
		t.Fatal(err)
	}
	if got := strings.Join(names, " "); got != "desk lib" {
		t.Errorf("packages: %s, want desk lib", got)
	}
	if !strings.Contains(log, "leaving out private-part") {
		t.Errorf("log %q doesn't say private-part is left out", log)
	}
	if _, _, err := resolve("app"); err == nil || !strings.Contains(err.Error(), `"unbuilt"`) {
		t.Errorf("a dependency a recipe here builds, not built: err = %v, want one naming it", err)
	}
	if _, _, err := resolve("private-part"); err == nil {
		t.Error("a package the image lists, not built and with no recipe: no error")
	}
}
