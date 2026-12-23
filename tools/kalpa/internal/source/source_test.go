package source

import (
	"archive/tar"
	"bytes"
	"compress/gzip"
	"context"
	"crypto/sha256"
	"encoding/binary"
	"encoding/hex"
	"errors"
	"hash/crc32"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/klauspost/compress/zstd"
	"github.com/ulikunitz/xz"
	"github.com/ulikunitz/xz/lzma"
)

var archiveTime = time.Date(2025, 7, 1, 12, 0, 0, 0, time.UTC)

type entry struct {
	name, body, link string
	typ              byte
}

func mkTar(t *testing.T, entries []entry) []byte {
	t.Helper()
	var buf bytes.Buffer
	tw := tar.NewWriter(&buf)
	for _, e := range entries {
		h := &tar.Header{Name: e.name, Mode: 0o644, Typeflag: e.typ, Linkname: e.link, ModTime: archiveTime}
		if e.typ == 0 {
			h.Typeflag = tar.TypeReg
		}
		if h.Typeflag == tar.TypeDir {
			h.Mode = 0o755
		}
		if h.Typeflag == tar.TypeReg {
			h.Size = int64(len(e.body))
		}
		if err := tw.WriteHeader(h); err != nil {
			t.Fatal(err)
		}
		tw.Write([]byte(e.body))
	}
	tw.Close()
	return buf.Bytes()
}

func save(t *testing.T, data []byte) (string, string) {
	p := filepath.Join(t.TempDir(), "src.tar")
	os.WriteFile(p, data, 0o644)
	sum := sha256.Sum256(data)
	return p, hex.EncodeToString(sum[:])
}

var project = []entry{
	{name: "hello-1.0/", typ: tar.TypeDir},
	{name: "hello-1.0/Makefile", body: "all:\n"},
	{name: "hello-1.0/src/main.c", body: "int main(){}\n"},
	{name: "hello-1.0/link", link: "src/main.c", typ: tar.TypeSymlink},
	{name: "hello-1.0/hard", link: "hello-1.0/Makefile", typ: tar.TypeLink},
}

func TestFetchVerifiesAndCaches(t *testing.T) {
	data := mkTar(t, project)
	p, sum := save(t, data)
	c := &Cache{Dir: t.TempDir()}
	got, err := c.Fetch(context.Background(), "file://"+p, sum)
	if err != nil {
		t.Fatal(err)
	}
	os.Remove(p) // second fetch must come from the cache
	if again, err := c.Fetch(context.Background(), "file://"+p, sum); err != nil || again != got {
		t.Fatalf("cache miss: %v", err)
	}
	bad := "0000000000000000000000000000000000000000000000000000000000000000"
	p2, _ := save(t, data)
	if _, err := c.Fetch(context.Background(), "file://"+p2, bad); !errors.Is(err, ErrHashMismatch) {
		t.Fatalf("want mismatch, got %v", err)
	}
	if _, err := os.Stat(c.Path(bad)); err == nil {
		t.Error("mismatched download was kept in the cache")
	}
	// A corrupted cache entry is re-fetched, not used.
	os.WriteFile(got, []byte("corrupt"), 0o644)
	p3, _ := save(t, data)
	if _, err := c.Fetch(context.Background(), "file://"+p3, sum); err != nil {
		t.Fatal(err)
	}
}

func TestExtractAllCompressions(t *testing.T) {
	raw := mkTar(t, project)
	var gz, xzb, zs bytes.Buffer
	g := gzip.NewWriter(&gz)
	g.Write(raw)
	g.Close()
	x, _ := xz.NewWriter(&xzb)
	x.Write(raw)
	x.Close()
	z, _ := zstd.NewWriter(&zs)
	z.Write(raw)
	z.Close()
	lz := mkLzip(t, raw)
	for name, data := range map[string][]byte{"tar": raw, "gz": gz.Bytes(), "xz": xzb.Bytes(), "zst": zs.Bytes(), "lz": lz} {
		t.Run(name, func(t *testing.T) {
			p, _ := save(t, data)
			dst := t.TempDir()
			if err := Extract(p, dst); err != nil {
				t.Fatal(err)
			}
			if b, _ := os.ReadFile(filepath.Join(dst, "src/main.c")); string(b) != "int main(){}\n" {
				t.Errorf("top folder not stripped or body wrong: %q", b)
			}
			if l, _ := os.Readlink(filepath.Join(dst, "link")); l != "src/main.c" {
				t.Errorf("symlink %q", l)
			}
			if b, _ := os.ReadFile(filepath.Join(dst, "hard")); string(b) != "all:\n" {
				t.Errorf("hard link body %q", b)
			}
		})
	}
}

// mkLzip wraps raw in an lzip member as lzip(1) writes one: header, an
// LZMA stream with an end marker, and the CRC32/size trailer.
func mkLzip(t *testing.T, raw []byte) []byte {
	t.Helper()
	var l bytes.Buffer
	w, err := lzma.WriterConfig{
		Properties: &lzma.Properties{LC: 3, LP: 0, PB: 2},
		DictCap:    1 << 16, Size: -1, EOSMarker: true,
	}.NewWriter(&l)
	if err != nil {
		t.Fatal(err)
	}
	w.Write(raw)
	w.Close()
	stream := l.Bytes()[13:] // drop the classic .lzma header
	var out bytes.Buffer
	out.WriteString("LZIP\x01")
	out.WriteByte(16) // dictionary 1 << 16
	out.Write(stream)
	var tr [20]byte
	binary.LittleEndian.PutUint32(tr[0:], crc32.ChecksumIEEE(raw))
	binary.LittleEndian.PutUint64(tr[4:], uint64(len(raw)))
	binary.LittleEndian.PutUint64(tr[12:], uint64(6+len(stream)+20))
	out.Write(tr[:])
	return out.Bytes()
}

func TestExtractNoCommonTop(t *testing.T) {
	p, _ := save(t, mkTar(t, []entry{{name: "a.txt", body: "a"}, {name: "dir/b.txt", body: "b"}}))
	dst := t.TempDir()
	if err := Extract(p, dst); err != nil {
		t.Fatal(err)
	}
	for _, f := range []string{"a.txt", "dir/b.txt"} {
		if _, err := os.Stat(filepath.Join(dst, f)); err != nil {
			t.Error(err)
		}
	}
}

func TestExtractRejectsEscapes(t *testing.T) {
	for name, entries := range map[string][]entry{
		"dotdot":   {{name: "x/ok", body: "1"}, {name: "y/../../evil", body: "x"}},
		"absolute": {{name: "/etc/evil", body: "x"}, {name: "other", body: "x"}},
		"symlink":  {{name: "a", link: "/tmp", typ: tar.TypeSymlink}, {name: "a/evil", body: "x"}},
	} {
		t.Run(name, func(t *testing.T) {
			p, _ := save(t, mkTar(t, entries))
			if err := Extract(p, t.TempDir()); !errors.Is(err, ErrUnsafe) {
				t.Fatalf("want ErrUnsafe, got %v", err)
			}
		})
	}
}

func TestExtractKeepsModTimes(t *testing.T) {
	p, _ := save(t, mkTar(t, project))
	dst := t.TempDir()
	if err := Extract(p, dst); err != nil {
		t.Fatal(err)
	}
	for _, f := range []string{"Makefile", "src/main.c"} { // src/ has no entry of its own
		fi, err := os.Stat(filepath.Join(dst, f))
		if err != nil {
			t.Fatal(err)
		}
		if !fi.ModTime().Equal(archiveTime) {
			t.Errorf("%s: mtime %v, want %v from the archive", f, fi.ModTime(), archiveTime)
		}
	}
}

func TestPlainFileIsNotAnArchive(t *testing.T) {
	p, _ := save(t, []byte("-----BEGIN CERTIFICATE-----\nMIIB...\n-----END CERTIFICATE-----\n"+strings.Repeat("x", 600)))
	if err := Extract(p, t.TempDir()); !errors.Is(err, ErrNotArchive) {
		t.Fatalf("got %v", err)
	}
}
