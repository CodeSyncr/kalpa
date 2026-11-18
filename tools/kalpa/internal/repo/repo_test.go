package repo

import (
	"archive/tar"
	"bytes"
	"crypto/ed25519"
	"io"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/sign"
)

func testSigner() *sign.Signer {
	return sign.NewSigner(ed25519.NewKeyFromSeed(bytes.Repeat([]byte{7}, 32)))
}

// tree builds a small install root. order flips the creation order and
// mtimes, which must not change the package bytes.
func tree(t *testing.T, order bool) string {
	t.Helper()
	root := t.TempDir()
	files := []struct{ p, body string }{
		{"usr/bin/hello", "#!/bin/sh\necho hi\n"},
		{"usr/lib/libhello.so.1.0", "ELF..."},
		{"usr/share/doc/hello/README", "read me\n"},
	}
	if order {
		for i, j := 0, len(files)-1; i < j; i, j = i+1, j-1 {
			files[i], files[j] = files[j], files[i]
		}
	}
	for i, f := range files {
		p := filepath.Join(root, f.p)
		os.MkdirAll(filepath.Dir(p), 0o755)
		mode := os.FileMode(0o644)
		if strings.Contains(f.p, "/bin/") {
			mode = 0o755
		}
		os.WriteFile(p, []byte(f.body), mode)
		os.Chmod(p, mode)
		ts := time.Unix(int64(1000+i*int(time.Hour/time.Second)), 0)
		os.Chtimes(p, ts, ts)
	}
	os.Symlink("libhello.so.1.0", filepath.Join(root, "usr/lib/libhello.so.1"))
	os.MkdirAll(filepath.Join(root, "var/empty"), 0o755)
	return root
}

func meta() Meta {
	return Meta{Name: "hello", Version: "1.0", Release: 1, Arch: "x86_64", License: []string{"MIT"},
		Description: "test", Recipe: "hello", SourceDateEpoch: 1700000000}
}

func TestPackagesAreByteIdentical(t *testing.T) {
	s := testSigner()
	var sums []string
	for _, order := range []bool{false, true} {
		root := tree(t, order)
		paths, err := Collect(root)
		if err != nil {
			t.Fatal(err)
		}
		p, err := Write(t.TempDir(), root, paths, meta(), s)
		if err != nil {
			t.Fatal(err)
		}
		sum, _ := FileSHA256(p)
		sums = append(sums, sum)
	}
	if sums[0] != sums[1] {
		t.Fatalf("same inputs gave different packages:\n%s\n%s", sums[0], sums[1])
	}
}

func TestOpenVerifyExtract(t *testing.T) {
	s := testSigner()
	root := tree(t, false)
	paths, _ := Collect(root)
	out := t.TempDir()
	p, err := Write(out, root, paths, meta(), s)
	if err != nil {
		t.Fatal(err)
	}
	if filepath.Base(p) != "hello-1.0-1.x86_64.kpk" {
		t.Errorf("file name %s", filepath.Base(p))
	}
	pkg, err := Open(p)
	if err != nil {
		t.Fatal(err)
	}
	if err := pkg.Verify(s.Public()); err != nil {
		t.Fatal(err)
	}
	if pkg.Meta.Files != 4 || pkg.Meta.InstalledSize == 0 {
		t.Errorf("meta: files=%d installed=%d", pkg.Meta.Files, pkg.Meta.InstalledSize)
	}
	entries, _ := pkg.Entries()
	if entries[0] != "usr/" || !contains(entries, "var/empty/") {
		t.Errorf("entries = %v", entries)
	}
	dst := t.TempDir()
	if err := pkg.Extract(dst); err != nil {
		t.Fatal(err)
	}
	if b, _ := os.ReadFile(filepath.Join(dst, "usr/bin/hello")); string(b) != "#!/bin/sh\necho hi\n" {
		t.Errorf("extracted body %q", b)
	}
	if fi, _ := os.Stat(filepath.Join(dst, "usr/bin/hello")); fi.Mode().Perm() != 0o755 {
		t.Errorf("mode %v", fi.Mode().Perm())
	}
	if l, _ := os.Readlink(filepath.Join(dst, "usr/lib/libhello.so.1")); l != "libhello.so.1.0" {
		t.Errorf("symlink -> %q", l)
	}
}

func contains(l []string, s string) bool {
	for _, x := range l {
		if x == s {
			return true
		}
	}
	return false
}

// rewrite copies a .kpk, letting edit change members.
func rewrite(t *testing.T, src string, edit func(name string, data []byte) []byte) string {
	t.Helper()
	f, _ := os.Open(src)
	defer f.Close()
	var buf bytes.Buffer
	tw := tar.NewWriter(&buf)
	tr := tar.NewReader(f)
	for {
		h, err := tr.Next()
		if err == io.EOF {
			break
		}
		data, _ := io.ReadAll(tr)
		data = edit(h.Name, data)
		h.Size = int64(len(data))
		tw.WriteHeader(h)
		tw.Write(data)
	}
	tw.Close()
	dst := filepath.Join(t.TempDir(), filepath.Base(src))
	os.WriteFile(dst, buf.Bytes(), 0o644)
	return dst
}

func TestTamperingIsCaught(t *testing.T) {
	s := testSigner()
	root := tree(t, false)
	paths, _ := Collect(root)
	p, _ := Write(t.TempDir(), root, paths, meta(), s)

	payload := rewrite(t, p, func(n string, d []byte) []byte {
		if n == "payload.tar.zst" {
			d = append([]byte{}, d...)
			d[len(d)/2] ^= 0xff
		}
		return d
	})
	if _, err := Open(payload); err == nil || !strings.Contains(err.Error(), "payload does not match") {
		t.Errorf("payload tamper: %v", err)
	}

	metaEdit := rewrite(t, p, func(n string, d []byte) []byte {
		if n == "meta.json" {
			return bytes.Replace(d, []byte(`"version": "1.0"`), []byte(`"version": "9.9"`), 1)
		}
		return d
	})
	pkg, err := Open(metaEdit)
	if err != nil {
		t.Fatal(err)
	}
	if err := pkg.Verify(s.Public()); err == nil {
		t.Error("edited meta.json still verified")
	}
}

func TestIndex(t *testing.T) {
	s := testSigner()
	dir := t.TempDir()
	for _, name := range []string{"zeta", "alpha"} {
		root := tree(t, false)
		paths, _ := Collect(root)
		m := meta()
		m.Name = name
		if _, err := Write(dir, root, paths, m, s); err != nil {
			t.Fatal(err)
		}
	}
	idx, err := BuildIndex(dir, "x86_64", s.Public(), s)
	if err != nil {
		t.Fatal(err)
	}
	if len(idx.Packages) != 2 || idx.Packages[0].Name != "alpha" {
		t.Fatalf("index = %+v", idx.Packages)
	}
	if _, err := LoadIndex(dir, s.Public()); err != nil {
		t.Fatal(err)
	}
	data, _ := os.ReadFile(filepath.Join(dir, "index.json"))
	os.WriteFile(filepath.Join(dir, "index.json"), bytes.Replace(data, []byte("alpha"), []byte("alphb"), 1), 0o644)
	if _, err := LoadIndex(dir, s.Public()); err == nil {
		t.Error("tampered index verified")
	}
	if _, err := BuildIndex(dir, "aarch64", s.Public(), s); err == nil {
		t.Error("indexed x86_64 packages as aarch64")
	}
}

func TestRejectsDeviceFiles(t *testing.T) {
	root := t.TempDir()
	if err := mkfifo(filepath.Join(root, "pipe")); err != nil {
		t.Skip("mkfifo:", err)
	}
	if _, err := Write(t.TempDir(), root, []string{"pipe"}, meta(), testSigner()); err == nil {
		t.Error("packaged a fifo")
	}
}
