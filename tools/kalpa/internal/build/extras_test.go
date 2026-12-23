package build

import (
	"os"
	"path/filepath"
	"testing"
)

// A resumed build links its extra files again over the last run's links;
// the cached files must come through whole (they used to be emptied, as
// copying onto a hard link truncates the file it shares).
func TestLinkExtrasTwiceKeepsTheCache(t *testing.T) {
	d := t.TempDir()
	cached := filepath.Join(d, "cache", "0123abcd")
	if err := os.MkdirAll(filepath.Dir(cached), 0o755); err != nil {
		t.Fatal(err)
	}
	want := "the source archive's bytes"
	if err := os.WriteFile(cached, []byte(want), 0o600); err != nil {
		t.Fatal(err)
	}
	extra := filepath.Join(d, "work", "extra")
	for run := 1; run <= 2; run++ {
		if err := linkExtras(extra, map[string]string{"swift.tar.gz": cached}); err != nil {
			t.Fatalf("run %d: %v", run, err)
		}
		for _, p := range []string{cached, filepath.Join(extra, "swift.tar.gz")} {
			b, err := os.ReadFile(p)
			if err != nil || string(b) != want {
				t.Fatalf("run %d: %s holds %q (%v), want %q", run, p, b, err, want)
			}
		}
	}
}
