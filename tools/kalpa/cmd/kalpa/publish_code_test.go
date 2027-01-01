package main

import (
	"archive/zip"
	"bytes"
	"crypto/ed25519"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/sign"
)

func TestPublishCode(t *testing.T) {
	signer := sign.NewSigner(ed25519.NewKeyFromSeed(bytes.Repeat([]byte{7}, 32)))
	store, crate := t.TempDir(), t.TempDir()

	// The real library is fit to publish, and gives the same bytes each time.
	lib, err := publishLibrary("../../../../code/library", store, signer)
	if err != nil {
		t.Fatal(err)
	}
	first, _ := os.ReadFile(filepath.Join(store, "library.json"))
	if _, err := publishLibrary("../../../../code/library", store, signer); err != nil {
		t.Fatal(err)
	}
	if again, _ := os.ReadFile(filepath.Join(store, "library.json")); !bytes.Equal(first, again) || len(lib.Tested) == 0 {
		t.Error("the second time gave something else")
	}
	for _, e := range lib.Extensions {
		if b, err := os.ReadFile(filepath.Join(store, "files", e.SHA256, e.File)); err != nil || describe(e.File, b) != e.codeFile {
			t.Errorf("%s: %v", e.ID, err)
		}
		z, err := zip.OpenReader(filepath.Join(store, "files", e.SHA256, e.File))
		if err != nil {
			t.Fatal(err)
		}
		if _, err := z.Open("extension/package.json"); err != nil {
			t.Errorf("%s: %v", e.ID, err)
		}
		z.Close()
	}

	write := func(p, text string) {
		p = filepath.Join(crate, p)
		if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(p, []byte(text), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	// A change without a new version is refused, and so is something needed that isn't there.
	manifest := func(version, about, depends string) {
		write("lib/kalpa.x/package.json", `{"name":"x","publisher":"kalpa","displayName":"X","description":"`+about+`","version":"`+version+`","extensionDependencies":[`+depends+`],"kalpa":{}}`)
	}
	other := t.TempDir()
	publish := func() error { _, err := publishLibrary(filepath.Join(crate, "lib"), other, signer); return err }
	write("lib/kalpa.x/README.md", "Hi.")
	for i, c := range []struct{ version, about, depends, want string }{
		{"1.0.0", "a", "", ""}, {"1.0.0", "b", "", "above 1.0.0"}, {"1.0.1", "b", "", ""}, {"1.0.2", "b", `"kalpa.y"`, "kalpa.y"}, {"1.0", "b", "", "three numbers"},
	} {
		manifest(c.version, c.about, c.depends)
		if err := publish(); (err == nil) != (c.want == "") || err != nil && !strings.Contains(err.Error(), c.want) {
			t.Errorf("%d: %v", i, err)
		}
	}

	// The app: not without saying what changed, and not twice under one version.
	write("target/mac/Kalpa-Code-0.10.0-arm64.zip", "zip")
	write("target/mac/Kalpa-Code-0.10.0.dmg", "dmg")
	write("CHANGES.md", "## 0.10.0\n\n- One\n- Two\n\n## 0.9.0\n- Old\n")
	app := func() (*codeApp, error) { return publishApp(crate, store, "", signer, time.Unix(0, 0)) }
	a, err := app()
	if err != nil {
		t.Fatal(err)
	}
	if a.Version != "0.10.0" || len(a.Notes) != 2 || a.Mac["arm64"].Size != 3 || a.Date != "1970-01-01" {
		t.Errorf("%+v", a)
	}
	// Installers for other systems may follow, but not change, and not be of another version.
	write("target/linux/Kalpa-Code-0.10.0-x86_64.deb", "deb")
	write("target/windows/Kalpa-Code-0.10.0-x86_64.exe", "exe!")
	if v, err := otherInstallers(crate, "0.10.0", "windows", map[string]codeFile{}); err != nil || len(v) != 1 || v[0].OS != "linux" {
		t.Errorf("without windows: %+v %v", v, err)
	}
	if a, err = publishApp(crate, store, "windows", signer, time.Unix(0, 0)); err != nil || len(a.Others) != 1 {
		t.Errorf("Linux first: %+v %v", a, err)
	}
	if a, err = app(); err != nil || len(a.Others) != 2 || a.Others[0].OS != "windows" || a.Others[0].Size != 4 || a.Others[1].Kind != "deb" {
		t.Errorf("%+v %v", a, err)
	} else if b, err := os.ReadFile(filepath.Join(store, "files", a.Others[1].SHA256, a.Others[1].File)); string(b) != "deb" {
		t.Errorf("%q %v", b, err)
	}
	if _, err := publishApp(crate, store, "windows", signer, time.Unix(0, 0)); err == nil {
		t.Error("an installer that is out was taken away")
	}
	write("target/linux/Kalpa-Code-0.10.0-x86_64.deb", "changed")
	if _, err := app(); err == nil {
		t.Error("an installer changed under the same version")
	}
	write("target/linux/Kalpa-Code-0.10.0-x86_64.deb", "deb")
	write("target/linux/Kalpa-Code-0.9.0-x86_64.tar.gz", "old")
	if _, err := app(); err == nil || !strings.Contains(err.Error(), "make.sh") {
		t.Errorf("an old installer was published: %v", err)
	}
	os.Remove(filepath.Join(crate, "target/linux/Kalpa-Code-0.9.0-x86_64.tar.gz"))
	write("target/mac/Kalpa-Code-0.10.0.dmg", "other")
	if _, err := app(); err == nil {
		t.Error("the same version was published twice")
	}
	if !newer("0.10.0", "0.9.9") || newer("1.0.0", "1.0.0") {
		t.Error("newer")
	}
	// A store that someone changed isn't built upon.
	write("x", "")
	if err := os.WriteFile(filepath.Join(store, "app.json"), []byte("{}"), 0o644); err != nil {
		t.Fatal(err)
	}
	if _, err := app(); err == nil {
		t.Error("a changed app.json was believed")
	}
}
