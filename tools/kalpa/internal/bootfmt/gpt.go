// Package bootfmt writes the boot-time formats Kalpa images need: GPT
// partition tables, newc cpio archives (initrds) and unified kernel images.
// Everything is deterministic: the same inputs give the same bytes.
package bootfmt

import (
	"crypto/sha256"
	"encoding/binary"
	"errors"
	"fmt"
	"hash/crc32"
	"io"
	"strings"
	"unicode/utf16"
)

// SectorSize of the images Kalpa writes.
const SectorSize = 512

// Well-known partition type GUIDs (UEFI spec and the Discoverable
// Partitions Specification).
const (
	TypeESP        = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b"
	TypeUsrX86_64  = "8484680c-9521-48c6-9c11-b0720656f69e"
	TypeUsrArm64   = "b0e01050-ee5f-4390-949a-9101b17104e9"
	TypeRootX86_64 = "4f68bce3-e8cd-4db1-96e7-fbcaf984b709"
	TypeRootArm64  = "b921b045-1df0-41c3-af44-4c6f280d3fae"
)

// GUID is a mixed-endian UEFI GUID.
type GUID [16]byte

// ParseGUID parses the canonical text form.
func ParseGUID(s string) (GUID, error) {
	var g GUID
	h := strings.ReplaceAll(s, "-", "")
	if len(h) != 32 {
		return g, fmt.Errorf("bad GUID %q", s)
	}
	var raw [16]byte
	for i := 0; i < 16; i++ {
		var b byte
		if _, err := fmt.Sscanf(h[2*i:2*i+2], "%02x", &b); err != nil {
			return g, fmt.Errorf("bad GUID %q", s)
		}
		raw[i] = b
	}
	// First three fields are little-endian on disk.
	g[0], g[1], g[2], g[3] = raw[3], raw[2], raw[1], raw[0]
	g[4], g[5] = raw[5], raw[4]
	g[6], g[7] = raw[7], raw[6]
	copy(g[8:], raw[8:])
	return g, nil
}

func (g GUID) String() string {
	return fmt.Sprintf("%02x%02x%02x%02x-%02x%02x-%02x%02x-%02x%02x-%02x%02x%02x%02x%02x%02x",
		g[3], g[2], g[1], g[0], g[5], g[4], g[7], g[6], g[8], g[9], g[10], g[11], g[12], g[13], g[14], g[15])
}

// DerivedGUID makes a stable, version-4-shaped GUID from seed, so partition
// and disk IDs follow from the image contents instead of a random source.
func DerivedGUID(seed string) GUID {
	sum := sha256.Sum256([]byte(seed))
	var raw [16]byte
	copy(raw[:], sum[:16])
	raw[6] = raw[6]&0x0f | 0x40
	raw[8] = raw[8]&0x3f | 0x80
	var g GUID
	g[0], g[1], g[2], g[3] = raw[3], raw[2], raw[1], raw[0]
	g[4], g[5] = raw[5], raw[4]
	g[6], g[7] = raw[7], raw[6]
	copy(g[8:], raw[8:])
	return g
}

// Partition is one GPT entry. Start and Size are in bytes and must be
// sector-aligned; Data (if set) is written at Start.
type Partition struct {
	Type  string // type GUID text
	ID    GUID
	Label string // up to 36 UTF-16 code units
	Start int64
	Size  int64
	Attrs uint64
	Data  io.Reader
}

const entries = 128
const entrySize = 128

// FirstUsable is the first byte after the primary GPT (34 sectors), and
// MiB-aligned starts are recommended for partitions.
const FirstUsable = 34 * SectorSize

// WriteGPT writes a whole disk image of size bytes to w (an io.WriterAt,
// typically a file): protective MBR, primary GPT, partition data, backup GPT.
func WriteGPT(w io.WriterAt, size int64, disk GUID, parts []Partition) error {
	if size%SectorSize != 0 {
		return errors.New("disk size must be a multiple of 512")
	}
	lastLBA := uint64(size/SectorSize - 1)
	lastUsable := lastLBA - 33
	table := make([]byte, entries*entrySize)
	for i, p := range parts {
		if p.Start%SectorSize != 0 || p.Size%SectorSize != 0 || p.Size == 0 {
			return fmt.Errorf("partition %q: start and size must be non-zero multiples of 512", p.Label)
		}
		first := uint64(p.Start / SectorSize)
		last := first + uint64(p.Size/SectorSize) - 1
		if first < 34 || last > lastUsable {
			return fmt.Errorf("partition %q does not fit the disk", p.Label)
		}
		t, err := ParseGUID(p.Type)
		if err != nil {
			return err
		}
		e := table[i*entrySize : (i+1)*entrySize]
		copy(e[0:16], t[:])
		copy(e[16:32], p.ID[:])
		binary.LittleEndian.PutUint64(e[32:], first)
		binary.LittleEndian.PutUint64(e[40:], last)
		binary.LittleEndian.PutUint64(e[48:], p.Attrs)
		name := utf16.Encode([]rune(p.Label))
		if len(name) > 36 {
			return fmt.Errorf("partition label %q is too long", p.Label)
		}
		for j, c := range name {
			binary.LittleEndian.PutUint16(e[56+2*j:], c)
		}
	}
	tableCRC := crc32.ChecksumIEEE(table)

	header := func(current, backup, tableLBA uint64) []byte {
		h := make([]byte, SectorSize)
		copy(h[0:8], "EFI PART")
		binary.LittleEndian.PutUint32(h[8:], 0x00010000)
		binary.LittleEndian.PutUint32(h[12:], 92)
		binary.LittleEndian.PutUint64(h[24:], current)
		binary.LittleEndian.PutUint64(h[32:], backup)
		binary.LittleEndian.PutUint64(h[40:], 34)
		binary.LittleEndian.PutUint64(h[48:], lastUsable)
		copy(h[56:72], disk[:])
		binary.LittleEndian.PutUint64(h[72:], tableLBA)
		binary.LittleEndian.PutUint32(h[80:], entries)
		binary.LittleEndian.PutUint32(h[84:], entrySize)
		binary.LittleEndian.PutUint32(h[88:], tableCRC)
		binary.LittleEndian.PutUint32(h[16:], crc32.ChecksumIEEE(h[:92]))
		return h
	}

	// Protective MBR.
	mbr := make([]byte, SectorSize)
	pe := mbr[446:462]
	pe[1], pe[2], pe[3] = 0x00, 0x02, 0x00
	pe[4] = 0xee
	pe[5], pe[6], pe[7] = 0xff, 0xff, 0xff
	binary.LittleEndian.PutUint32(pe[8:], 1)
	n := lastLBA
	if n > 0xffffffff {
		n = 0xffffffff
	}
	binary.LittleEndian.PutUint32(pe[12:], uint32(n))
	mbr[510], mbr[511] = 0x55, 0xaa

	writes := []struct {
		off  int64
		data []byte
	}{
		{0, mbr},
		{1 * SectorSize, header(1, lastLBA, 2)},
		{2 * SectorSize, table},
		{int64(lastLBA-32) * SectorSize, table},
		{int64(lastLBA) * SectorSize, header(lastLBA, 1, lastLBA-32)},
	}
	for _, wr := range writes {
		if _, err := w.WriteAt(wr.data, wr.off); err != nil {
			return err
		}
	}
	for _, p := range parts {
		if p.Data == nil {
			continue
		}
		n, err := io.Copy(io.NewOffsetWriter(w, p.Start), p.Data)
		if err != nil {
			return fmt.Errorf("partition %q: %w", p.Label, err)
		}
		if n > p.Size {
			return fmt.Errorf("partition %q: %d bytes of data in a %d-byte partition", p.Label, n, p.Size)
		}
	}
	return nil
}

// AlignUp rounds n up to a multiple of a.
func AlignUp(n, a int64) int64 { return (n + a - 1) / a * a }

// MiB is a mebibyte.
const MiB = 1 << 20

// PartInfo is one entry read back from a GPT.
type PartInfo struct {
	Label string
	Type  string
	Start int64 // bytes
	Size  int64 // bytes
}

// ReadGPT reads the primary GPT of a disk image (512-byte sectors).
func ReadGPT(r io.ReaderAt) ([]PartInfo, error) {
	hdr := make([]byte, 92)
	if _, err := r.ReadAt(hdr, 512); err != nil {
		return nil, err
	}
	if string(hdr[0:8]) != "EFI PART" {
		return nil, errors.New("no GPT header")
	}
	entLBA := int64(binary.LittleEndian.Uint64(hdr[72:]))
	n := int(binary.LittleEndian.Uint32(hdr[80:]))
	sz := int(binary.LittleEndian.Uint32(hdr[84:]))
	if sz < 128 || n > 1024 {
		return nil, errors.New("bad GPT entry table")
	}
	tbl := make([]byte, n*sz)
	if _, err := r.ReadAt(tbl, entLBA*512); err != nil {
		return nil, err
	}
	var out []PartInfo
	for i := 0; i < n; i++ {
		e := tbl[i*sz : (i+1)*sz]
		if allZero(e[0:16]) {
			continue
		}
		first := int64(binary.LittleEndian.Uint64(e[32:]))
		last := int64(binary.LittleEndian.Uint64(e[40:]))
		var name []rune
		for j := 56; j+1 < 128; j += 2 {
			c := binary.LittleEndian.Uint16(e[j:])
			if c == 0 {
				break
			}
			name = append(name, rune(c))
		}
		out = append(out, PartInfo{Label: string(name), Type: guidString(e[0:16]), Start: first * 512, Size: (last - first + 1) * 512})
	}
	return out, nil
}

func allZero(b []byte) bool {
	for _, c := range b {
		if c != 0 {
			return false
		}
	}
	return true
}

// guidString formats GPT's mixed-endian GUID bytes.
func guidString(b []byte) string {
	return fmt.Sprintf("%08x-%04x-%04x-%x-%x", binary.LittleEndian.Uint32(b[0:]), binary.LittleEndian.Uint16(b[4:]),
		binary.LittleEndian.Uint16(b[6:]), b[8:10], b[10:16])
}
