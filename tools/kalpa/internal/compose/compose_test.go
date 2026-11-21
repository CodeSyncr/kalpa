package compose

import (
	"os"
	"path/filepath"
	"testing"
)

func TestMergeMove(t *testing.T) {
	d := t.TempDir()
	w := func(p, s string) {
		os.MkdirAll(filepath.Dir(filepath.Join(d, p)), 0o755)
		os.WriteFile(filepath.Join(d, p), []byte(s), 0o644)
	}
	w("src/pam.d/other", "ours")
	w("src/hostname", "kalpa")
	w("dst/pam.d/other", "systemd")
	w("dst/pam.d/system-auth", "systemd")
	if err := mergeMove(filepath.Join(d, "src"), filepath.Join(d, "dst")); err != nil {
		t.Fatal(err)
	}
	for p, want := range map[string]string{"dst/pam.d/other": "ours", "dst/pam.d/system-auth": "systemd", "dst/hostname": "kalpa"} {
		if b, _ := os.ReadFile(filepath.Join(d, p)); string(b) != want {
			t.Errorf("%s = %q, want %q", p, b, want)
		}
	}
	if _, err := os.Stat(filepath.Join(d, "src")); !os.IsNotExist(err) {
		t.Error("src still exists")
	}
}

func TestMergeSbin(t *testing.T) {
	d := t.TempDir()
	os.MkdirAll(filepath.Join(d, "usr/bin"), 0o755)
	os.MkdirAll(filepath.Join(d, "usr/sbin"), 0o755)
	os.WriteFile(filepath.Join(d, "usr/bin/ls"), nil, 0o755)
	os.WriteFile(filepath.Join(d, "usr/sbin/ip"), nil, 0o755)
	if err := mergeSbin(d); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(filepath.Join(d, "usr/bin/ip")); err != nil {
		t.Error(err)
	}
	if l, _ := os.Readlink(filepath.Join(d, "usr/sbin")); l != "bin" {
		t.Errorf("usr/sbin -> %q", l)
	}
	os.WriteFile(filepath.Join(d, "usr/bin/x"), nil, 0o755)
	if err := mergeSbin(d); err != nil {
		t.Errorf("second run: %v", err)
	}
}
