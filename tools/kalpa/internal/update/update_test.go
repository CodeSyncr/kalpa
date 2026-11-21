package update

import (
	"bytes"
	"crypto/ed25519"
	"encoding/binary"
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"testing"

	"github.com/CodeSyncr/kalpa/tools/kalpa/internal/sign"
)

// vectorData is the shared test input: n bytes from SplitMix64(seed), little endian.
func vectorData(seed uint64, n int) []byte {
	s := SplitMix64(seed)
	b := make([]byte, n+8)
	for i := 0; i < n; i += 8 {
		binary.LittleEndian.PutUint64(b[i:], s.Next())
	}
	return b[:n]
}

type vector struct {
	Name    string `json:"name"`
	Seed    uint64 `json:"seed"`
	Size    int    `json:"size"`
	Lengths []int  `json:"lengths"`
}

func cutAll(b []byte) []int {
	var out []int
	Chunks(bytes.NewReader(b), func(c []byte) error { out = append(out, len(c)); return nil })
	return out
}

// TestVectors pins chunk boundaries; kalpad's chunker checks the same file.
// UPDATE_VECTORS=1 rewrites it (only when the definition changes on purpose).
func TestVectors(t *testing.T) {
	path := filepath.Join("..", "..", "..", "..", "tests", "update", "fastcdc-vectors.json")
	var vs []vector
	for _, c := range []struct {
		name string
		seed uint64
		size int
	}{{"random-4MiB", 1, 4 << 20}, {"random-odd", 7, 1<<20 + 12345}, {"small", 3, 1000}} {
		vs = append(vs, vector{c.name, c.seed, c.size, cutAll(vectorData(c.seed, c.size))})
	}
	zero := vector{"zeros-1MiB", 0, 1 << 20, cutAll(make([]byte, 1<<20))}
	vs = append(vs, zero)
	if os.Getenv("UPDATE_VECTORS") == "1" {
		b, _ := json.MarshalIndent(vs, "", "  ")
		os.MkdirAll(filepath.Dir(path), 0o755)
		if err := os.WriteFile(path, append(b, '\n'), 0o644); err != nil {
			t.Fatal(err)
		}
		return
	}
	b, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	var want []vector
	json.Unmarshal(b, &want)
	gotJSON, _ := json.Marshal(vs)
	wantJSON, _ := json.Marshal(want)
	if !bytes.Equal(gotJSON, wantJSON) {
		t.Fatalf("chunk boundaries changed:\n got %s\nwant %s", gotJSON, wantJSON)
	}
}

func TestChunkSizesAndShiftResistance(t *testing.T) {
	b := vectorData(1, 8<<20)
	ls := cutAll(b)
	total := 0
	for i, l := range ls {
		total += l
		if l > MaxChunk || (l < MinChunk && i != len(ls)-1) {
			t.Fatalf("chunk %d has %d bytes", i, l)
		}
	}
	if total != len(b) {
		t.Fatalf("chunks cover %d of %d bytes", total, len(b))
	}
	if avg := total / len(ls); avg < 40<<10 || avg > 100<<10 {
		t.Errorf("average chunk %d bytes", avg)
	}
	// Insert 100 bytes near the start: almost every later chunk is unchanged.
	shifted := append(append(append([]byte{}, b[:5000]...), make([]byte, 100)...), b[5000:]...)
	set := map[string]bool{}
	Chunks(bytes.NewReader(b), func(c []byte) error { set[string(c)] = true; return nil })
	same, n := 0, 0
	Chunks(bytes.NewReader(shifted), func(c []byte) error {
		n++
		if set[string(c)] {
			same++
		}
		return nil
	})
	if same < n-3 {
		t.Errorf("only %d of %d chunks survive a 100-byte insert", same, n)
	}
}

func TestStoreAndManifest(t *testing.T) {
	dir := t.TempDir()
	src := filepath.Join(dir, "usr.img")
	os.WriteFile(src, vectorData(9, 1<<20), 0o644)
	st := &Store{Dir: filepath.Join(dir, "store")}
	f, added, err := st.AddFile(src, "")
	if err != nil {
		t.Fatal(err)
	}
	if added != len(f.Chunks) || f.Size != 1<<20 {
		t.Fatalf("added %d of %d chunks, size %d", added, len(f.Chunks), f.Size)
	}
	if _, again, _ := st.AddFile(src, ""); again != 0 {
		t.Errorf("re-adding wrote %d chunks", again)
	}
	_, priv, _ := ed25519.GenerateKey(nil)
	signer := sign.NewSigner(priv)
	m := &Manifest{Format: Format, Image: "kalpa-pc", Arch: "x86_64", Version: "1", Channel: "dev", Usr: f}
	if err := st.Publish(m, signer); err != nil {
		t.Fatal(err)
	}
	body, _ := os.ReadFile(filepath.Join(st.Dir, "dev/kalpa-pc/x86_64/manifest.json"))
	sig, _ := os.ReadFile(filepath.Join(st.Dir, "dev/kalpa-pc/x86_64/manifest.json.sig"))
	got, err := VerifyManifest(body, sig, signer.Public())
	if err != nil || got.Usr.SHA256 != f.SHA256 {
		t.Fatalf("verify: %v", err)
	}
	bad := bytes.Replace(body, []byte(`"version": "1"`), []byte(`"version": "2"`), 1)
	if _, err := VerifyManifest(bad, sig, signer.Public()); !errors.Is(err, ErrTampered) {
		t.Errorf("tampered manifest accepted: %v", err)
	}
}
