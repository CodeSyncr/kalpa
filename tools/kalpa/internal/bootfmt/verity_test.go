package bootfmt

import (
	"encoding/hex"
	"math/rand"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
)

func TestFormatVerityMatchesVeritysetup(t *testing.T) {
	for _, blocks := range []int{1, 128, 129, 20000} {
		dir := t.TempDir()
		data := filepath.Join(dir, "data")
		b := make([]byte, blocks*VerityBlock)
		rand.New(rand.NewSource(int64(blocks))).Read(b)
		os.WriteFile(data, b, 0o644)
		var salt [32]byte
		var uuid [16]byte
		salt[0], salt[31] = 0xab, 0xcd
		uuid[0], uuid[6], uuid[8] = 0x12, 0x40, 0x80 // version 4, variant 1
		v, err := FormatVerityFile(data, filepath.Join(dir, "hash"), salt, uuid)
		if err != nil {
			t.Fatal(err)
		}
		if v.DataBlocks != uint64(blocks) {
			t.Fatalf("data blocks %d", v.DataBlocks)
		}
		vs, err := exec.LookPath("veritysetup")
		if err != nil {
			continue
		}
		// veritysetup's own format must give the same root hash...
		ref := filepath.Join(dir, "hash.ref")
		out, err := exec.Command(vs, "format", "--salt="+hex.EncodeToString(salt[:]), "--uuid=12000000-0000-4000-8000-000000000000", data, ref).CombinedOutput()
		if err != nil {
			t.Fatalf("veritysetup format: %v\n%s", err, out)
		}
		if !strings.Contains(string(out), hex.EncodeToString(v.RootHash[:])) {
			t.Errorf("%d blocks: root hash %x not in veritysetup output:\n%s", blocks, v.RootHash, out)
		}
		// ...and the same bytes on disk.
		mine, _ := os.ReadFile(filepath.Join(dir, "hash"))
		theirs, _ := os.ReadFile(ref)
		if len(theirs) < len(mine) || string(theirs[:len(mine)]) != string(mine) {
			t.Errorf("%d blocks: hash device differs from veritysetup's (%d vs %d bytes)", blocks, len(mine), len(theirs))
		}
		if out, err := exec.Command(vs, "verify", data, filepath.Join(dir, "hash"), hex.EncodeToString(v.RootHash[:])).CombinedOutput(); err != nil {
			t.Errorf("veritysetup verify: %v\n%s", err, out)
		}
	}
}
