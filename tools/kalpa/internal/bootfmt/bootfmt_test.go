package bootfmt

import (
	"bytes"
	"debug/pe"
	"encoding/binary"
	"hash/crc32"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestGUIDBytes(t *testing.T) {
	g, err := ParseGUID(TypeESP)
	if err != nil {
		t.Fatal(err)
	}
	want := []byte{0x28, 0x73, 0x2a, 0xc1, 0x1f, 0xf8, 0xd2, 0x11, 0xba, 0x4b, 0x00, 0xa0, 0xc9, 0x3e, 0xc9, 0x3b}
	if !bytes.Equal(g[:], want) || g.String() != TypeESP {
		t.Fatalf("ESP GUID encodes as % x / %s", g[:], g)
	}
	a, b := DerivedGUID("kalpa-pc usr-a"), DerivedGUID("kalpa-pc usr-a")
	if a != b || a == DerivedGUID("other") || a.String()[14] != '4' {
		t.Errorf("derived GUIDs: %s %s", a, b)
	}
}

type mem struct{ b []byte }

func (m *mem) WriteAt(p []byte, off int64) (int, error) {
	if int(off)+len(p) > len(m.b) {
		m.b = append(m.b, make([]byte, int(off)+len(p)-len(m.b))...)
	}
	copy(m.b[off:], p)
	return len(p), nil
}

func TestGPT(t *testing.T) {
	size := int64(64 * MiB)
	m := &mem{b: make([]byte, size)}
	parts := []Partition{
		{Type: TypeESP, ID: DerivedGUID("esp"), Label: "ESP", Start: 1 * MiB, Size: 8 * MiB, Data: strings.NewReader("FATDATA")},
		{Type: TypeUsrX86_64, ID: DerivedGUID("usr"), Label: "kalpa-usr-a", Start: 9 * MiB, Size: 32 * MiB, Data: strings.NewReader("EROFS")},
	}
	if err := WriteGPT(m, size, DerivedGUID("disk"), parts); err != nil {
		t.Fatal(err)
	}
	if m.b[510] != 0x55 || m.b[511] != 0xaa || m.b[446+4] != 0xee {
		t.Error("bad protective MBR")
	}
	for _, lba := range []int64{1, size/512 - 1} {
		h := append([]byte{}, m.b[lba*512:lba*512+92]...)
		if string(h[:8]) != "EFI PART" {
			t.Fatalf("no GPT header at LBA %d", lba)
		}
		want := binary.LittleEndian.Uint32(h[16:])
		binary.LittleEndian.PutUint32(h[16:], 0)
		if crc32.ChecksumIEEE(h) != want {
			t.Errorf("header CRC wrong at LBA %d", lba)
		}
		tableLBA := binary.LittleEndian.Uint64(m.b[lba*512+72:])
		table := m.b[tableLBA*512 : tableLBA*512+128*128]
		if crc32.ChecksumIEEE(table) != binary.LittleEndian.Uint32(m.b[lba*512+88:]) {
			t.Errorf("table CRC wrong for header at LBA %d", lba)
		}
	}
	e := m.b[2*512+128 : 2*512+256]
	if binary.LittleEndian.Uint64(e[32:]) != 9*MiB/512 || binary.LittleEndian.Uint16(e[56:]) != 'k' {
		t.Errorf("second entry: % x", e[32:64])
	}
	if string(m.b[9*MiB:9*MiB+5]) != "EROFS" || string(m.b[1*MiB:1*MiB+7]) != "FATDATA" {
		t.Error("partition data not at its start")
	}
	tooBig := []Partition{{Type: TypeESP, Label: "x", Start: 1 * MiB, Size: 64 * MiB}}
	if err := WriteGPT(&mem{}, size, GUID{}, tooBig); err == nil {
		t.Error("accepted a partition past the end of the disk")
	}
}

func TestCpio(t *testing.T) {
	root := t.TempDir()
	os.MkdirAll(filepath.Join(root, "usr/bin"), 0o755)
	os.WriteFile(filepath.Join(root, "usr/bin/hello"), []byte("#!/bin/sh\n"), 0o755)
	os.Symlink("usr/lib/systemd/systemd", filepath.Join(root, "init"))
	var a, b bytes.Buffer
	paths := []string{"usr/bin/hello", "init", "usr", "usr/bin"}
	if err := WriteCpio(&a, root, paths, 100); err != nil {
		t.Fatal(err)
	}
	WriteCpio(&b, root, []string{"usr", "init", "usr/bin", "usr/bin/hello"}, 100)
	if !bytes.Equal(a.Bytes(), b.Bytes()) {
		t.Error("cpio depends on input order")
	}
	s := a.String()
	for _, want := range []string{"070701", "init\x00", "usr/lib/systemd/systemd", "usr/bin/hello\x00", "#!/bin/sh", "TRAILER!!!"} {
		if !strings.Contains(s, want) {
			t.Errorf("cpio lacks %q", want)
		}
	}
	if a.Len()%4 != 0 {
		t.Error("cpio not 4-byte padded")
	}
	if strings.Index(s, "usr\x00") > strings.Index(s, "usr/bin\x00") {
		t.Error("directory after its child")
	}
}

// fakeStub builds a minimal PE32+ file with one .text section.
func fakeStub(headerRoom int) []byte {
	const peOff = 0x40
	b := make([]byte, 0x1000)
	b[0], b[1] = 'M', 'Z'
	binary.LittleEndian.PutUint32(b[0x3c:], peOff)
	copy(b[peOff:], "PE\x00\x00")
	coff := peOff + 4
	binary.LittleEndian.PutUint16(b[coff:], 0x8664)
	binary.LittleEndian.PutUint16(b[coff+2:], 1)
	binary.LittleEndian.PutUint16(b[coff+16:], 240)
	binary.LittleEndian.PutUint16(b[coff+18:], 0x2022)
	opt := coff + 20
	binary.LittleEndian.PutUint16(b[opt:], 0x20b)
	binary.LittleEndian.PutUint32(b[opt+16:], 0x1000) // entry
	binary.LittleEndian.PutUint32(b[opt+32:], 0x1000) // section alignment
	binary.LittleEndian.PutUint32(b[opt+36:], 0x200)  // file alignment
	binary.LittleEndian.PutUint32(b[opt+56:], 0x2000) // size of image
	table := opt + 240
	hdrs := table + 40 + headerRoom
	hdrsAligned := (hdrs + 0x1ff) &^ 0x1ff
	binary.LittleEndian.PutUint32(b[opt+60:], uint32(hdrsAligned))
	binary.LittleEndian.PutUint32(b[opt+108:], 16)
	s := b[table : table+40]
	copy(s, ".text")
	binary.LittleEndian.PutUint32(s[8:], 0x10)
	binary.LittleEndian.PutUint32(s[12:], 0x1000)
	binary.LittleEndian.PutUint32(s[16:], 0x200)
	binary.LittleEndian.PutUint32(s[20:], uint32(hdrsAligned))
	binary.LittleEndian.PutUint32(s[36:], 0x60000020)
	b = b[:hdrsAligned+0x200]
	copy(b[hdrsAligned:], "TEXTCODE")
	return b
}

func TestUKI(t *testing.T) {
	for _, room := range []int{400, 0} { // room for new headers, and none (forces a shift)
		stub := fakeStub(room)
		secs := []UKISection{
			{".osrel", []byte("ID=kalpa\n")},
			{".cmdline", []byte("quiet")},
			{".uname", []byte("7.3.5")},
			{".initrd", bytes.Repeat([]byte{1}, 3000)},
			{".linux", bytes.Repeat([]byte{2}, 5000)},
		}
		out, err := BuildUKI(stub, secs)
		if err != nil {
			t.Fatalf("room %d: %v", room, err)
		}
		f, err := pe.NewFile(bytes.NewReader(out))
		if err != nil {
			t.Fatalf("room %d: result is not valid PE: %v", room, err)
		}
		if len(f.Sections) != 6 {
			t.Fatalf("room %d: %d sections", room, len(f.Sections))
		}
		text, _ := f.Sections[0].Data()
		if !bytes.HasPrefix(text, []byte("TEXTCODE")) {
			t.Errorf("room %d: .text moved wrongly", room)
		}
		prevEnd := uint32(0)
		for i, s := range secs {
			got := f.Section(s.Name)
			if got == nil {
				t.Fatalf("missing %s", s.Name)
			}
			d, _ := got.Data()
			if !bytes.Equal(d[:got.VirtualSize], s.Data) {
				t.Errorf("room %d: %s data differs", room, s.Name)
			}
			if got.VirtualAddress%0x1000 != 0 || got.VirtualAddress < prevEnd || (i == 0 && got.VirtualAddress < 0x2000) {
				t.Errorf("room %d: %s at VA %#x", room, s.Name, got.VirtualAddress)
			}
			prevEnd = got.VirtualAddress + got.VirtualSize
		}
		oh := f.OptionalHeader.(*pe.OptionalHeader64)
		if oh.SizeOfImage < prevEnd || oh.SizeOfImage%0x1000 != 0 {
			t.Errorf("room %d: SizeOfImage %#x", room, oh.SizeOfImage)
		}
		again, _ := BuildUKI(stub, secs)
		if !bytes.Equal(out, again) {
			t.Error("UKI not deterministic")
		}
	}
	if _, err := BuildUKI(fakeStub(400), []UKISection{{".text", nil}}); err == nil {
		t.Error("accepted a duplicate section")
	}
}

func TestSecureBootSign(t *testing.T) {
	dir := t.TempDir()
	if err := GenerateSecureBootKeys(dir, "Kalpa test"); err != nil {
		t.Fatal(err)
	}
	if err := GenerateSecureBootKeys(dir, "Kalpa test"); err == nil {
		t.Error("keys replaced")
	}
	s, err := LoadPESigner(dir)
	if err != nil {
		t.Fatal(err)
	}
	uki, err := BuildUKI(fakeStub(400), []UKISection{{Name: ".linux", Data: bytes.Repeat([]byte{7}, 100000)}})
	if err != nil {
		t.Fatal(err)
	}
	a, err := s.Sign(uki)
	if err != nil {
		t.Fatal(err)
	}
	if err := s.Verify(a); err != nil {
		t.Errorf("verify: %v", err)
	}
	bad := append([]byte{}, a...)
	bad[len(uki)/2] ^= 1
	if err := s.Verify(bad); err == nil {
		t.Error("tampered binary verified")
	}
}

func TestReadGPTRoundTrip(t *testing.T) {
	size := int64(64 * MiB)
	m := &mem{b: make([]byte, size)}
	parts := []Partition{
		{Type: TypeESP, ID: DerivedGUID("a"), Label: "ESP", Start: MiB, Size: 8 * MiB},
		{Type: TypeUsrX86_64, ID: DerivedGUID("b"), Label: "kalpa-usr-a", Start: 9 * MiB, Size: 16 * MiB},
	}
	if err := WriteGPT(m, size, DerivedGUID("disk"), parts); err != nil {
		t.Fatal(err)
	}
	got, err := ReadGPT(bytes.NewReader(m.b))
	if err != nil {
		t.Fatal(err)
	}
	if len(got) != 2 || got[1].Label != "kalpa-usr-a" || got[1].Start != 9*MiB || got[1].Size != 16*MiB || got[0].Type != TypeESP {
		t.Fatalf("read back %+v", got)
	}
}
