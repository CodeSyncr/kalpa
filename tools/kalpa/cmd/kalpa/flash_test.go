package main

import (
	"bytes"
	"os"
	"path/filepath"
	"testing"
)

// sparseCopy must give back the same bytes, zero runs and a trailing hole
// included.
func TestSparseCopy(t *testing.T) {
	src := make([]byte, 3<<20+123)
	copy(src[10:], "kalpa")
	copy(src[1<<20+70000:], bytes.Repeat([]byte{7}, 90000))
	dst := filepath.Join(t.TempDir(), "disk.raw")
	f, err := os.Create(dst)
	if err != nil {
		t.Fatal(err)
	}
	n, err := sparseCopy(f, bytes.NewReader(src))
	if err != nil {
		t.Fatal(err)
	}
	if err := f.Truncate(n); err != nil {
		t.Fatal(err)
	}
	f.Close()
	got, err := os.ReadFile(dst)
	if err != nil {
		t.Fatal(err)
	}
	if n != int64(len(src)) || !bytes.Equal(got, src) {
		t.Fatalf("copied %d bytes, want %d; contents equal: %v", n, len(src), bytes.Equal(got, src))
	}
}
