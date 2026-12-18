package main

import (
	"image"
	"strings"
)

// imageDiff is the mean absolute difference per colour channel (0-255)
// between a and the same pixels of b; flip compares a upside down.
func imageDiff(a, b image.Image, flip bool) float64 {
	ab, bb := a.Bounds(), b.Bounds()
	var sum, n float64
	for y := 0; y < ab.Dy(); y++ {
		ay := y
		if flip {
			ay = ab.Dy() - 1 - y
		}
		for x := 0; x < ab.Dx(); x++ {
			if bb.Min.X+x >= bb.Max.X || bb.Min.Y+y >= bb.Max.Y {
				return 255
			}
			r1, g1, b1, _ := a.At(ab.Min.X+x, ab.Min.Y+ay).RGBA()
			r2, g2, b2, _ := b.At(bb.Min.X+x, bb.Min.Y+y).RGBA()
			for _, d := range [3]int{int(r1>>8) - int(r2>>8), int(g1>>8) - int(g2>>8), int(b1>>8) - int(b2>>8)} {
				if d < 0 {
					d = -d
				}
				sum += float64(d)
			}
			n += 3
		}
	}
	if n == 0 {
		return 255
	}
	return sum / n
}

func firstLines(s string, n int) string {
	l := strings.Split(s, "\n")
	if len(l) > n {
		l = l[:n]
	}
	return strings.Join(l, "; ")
}
