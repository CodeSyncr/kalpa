package main

import (
	"image"
	"image/color"
	"testing"
)

func TestImageDiff(t *testing.T) {
	// A light bar over a dark field, and the same picture inside a larger one.
	a := image.NewRGBA(image.Rect(0, 0, 4, 4))
	b := image.NewRGBA(image.Rect(0, 0, 8, 8))
	for y := 0; y < 8; y++ {
		for x := 0; x < 8; x++ {
			c := color.RGBA{20, 20, 40, 255}
			if y == 0 {
				c = color.RGBA{250, 248, 240, 255}
			}
			b.Set(x, y, c)
			if x < 4 && y < 4 {
				a.Set(x, y, c)
			}
		}
	}
	if d := imageDiff(a, b, false); d != 0 {
		t.Errorf("same pixels differ by %v", d)
	}
	if d := imageDiff(a, b, true); d < 50 {
		t.Errorf("upside down differs by only %v", d)
	}
	if d := imageDiff(b, a, false); d != 255 {
		t.Errorf("larger than the reference: %v, want 255", d)
	}
}
