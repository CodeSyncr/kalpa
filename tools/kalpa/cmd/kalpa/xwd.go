package main

import (
	"encoding/binary"
	"errors"
	"fmt"
	"image"
	"image/color"
	"image/png"
	"math/bits"
	"os"
)

// xwdToPNG converts an X window dump in ZPixmap format, such as the screen
// Xvfb keeps in -fbdir, to a PNG.
func xwdToPNG(src, dst string) error {
	b, err := os.ReadFile(src)
	if err != nil {
		return err
	}
	if len(b) < 100 {
		return errors.New("xwd: short header")
	}
	h := make([]uint32, 25)
	for i := range h {
		h[i] = binary.BigEndian.Uint32(b[i*4:])
	}
	hdrSize, version, format := h[0], h[1], h[2]
	w, ht := int(h[4]), int(h[5])
	lsb := h[7] == 0
	bpp, stride := int(h[11]), int(h[12])
	rm, gm, bm := h[14], h[15], h[16]
	ncolors := int(h[19])
	if version != 7 || format != 2 || (bpp != 32 && bpp != 24) || w <= 0 || ht <= 0 {
		return fmt.Errorf("xwd: unsupported dump (version %d, format %d, %d bits per pixel)", version, format, bpp)
	}
	off := int(hdrSize) + ncolors*12
	if off+stride*ht > len(b) {
		return errors.New("xwd: short pixel data")
	}
	chan8 := func(p, mask uint32) uint8 {
		if mask == 0 {
			return 0
		}
		v := (p & mask) >> bits.TrailingZeros32(mask)
		max := mask >> bits.TrailingZeros32(mask)
		return uint8(v * 255 / max)
	}
	img := image.NewRGBA(image.Rect(0, 0, w, ht))
	n := bpp / 8
	for y := 0; y < ht; y++ {
		row := b[off+y*stride:]
		for x := 0; x < w; x++ {
			var p uint32
			for k := 0; k < n; k++ {
				c := uint32(row[x*n+k])
				if lsb {
					p |= c << (8 * k)
				} else {
					p = p<<8 | c
				}
			}
			img.SetRGBA(x, y, color.RGBA{chan8(p, rm), chan8(p, gm), chan8(p, bm), 255})
		}
	}
	f, err := os.Create(dst)
	if err != nil {
		return err
	}
	if err := png.Encode(f, img); err != nil {
		f.Close()
		return err
	}
	return f.Close()
}
