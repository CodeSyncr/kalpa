package main

import (
	"encoding/binary"
	"image/png"
	"os"
	"path/filepath"
	"testing"
)

// A 2x1 dump as Xvfb writes it (32 bits per pixel, LSB first, 0xRRGGBB
// masks) comes out with the right colours.
func TestXwdToPNG(t *testing.T) {
	hdr := make([]uint32, 25)
	hdr[0], hdr[1], hdr[2], hdr[3] = 100+8, 7, 2, 24 // header size (with name), version, ZPixmap, depth
	hdr[4], hdr[5] = 2, 1                            // width, height
	hdr[7], hdr[11], hdr[12] = 0, 32, 8              // LSB first, 32 bpp, 8 bytes per line
	hdr[14], hdr[15], hdr[16] = 0xff0000, 0xff00, 0xff
	var b []byte
	for _, v := range hdr {
		b = binary.BigEndian.AppendUint32(b, v)
	}
	b = append(b, "Xvfb\x00\x00\x00\x00"...)
	b = append(b, 0x30, 0x20, 0x10, 0, 0xff, 0x00, 0x80, 0) // B,G,R,X: #102030, #8000ff
	dir := t.TempDir()
	src, dst := filepath.Join(dir, "s.xwd"), filepath.Join(dir, "s.png")
	if err := os.WriteFile(src, b, 0o644); err != nil {
		t.Fatal(err)
	}
	if err := xwdToPNG(src, dst); err != nil {
		t.Fatal(err)
	}
	f, err := os.Open(dst)
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	img, err := png.Decode(f)
	if err != nil {
		t.Fatal(err)
	}
	for i, want := range [][3]uint32{{0x10, 0x20, 0x30}, {0x80, 0x00, 0xff}} {
		r, g, bl, _ := img.At(i, 0).RGBA()
		if got := [3]uint32{r >> 8, g >> 8, bl >> 8}; got != want {
			t.Errorf("pixel %d: got %x, want %x", i, got, want)
		}
	}
}
