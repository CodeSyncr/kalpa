package main

import (
	"encoding/binary"
	"io"
	"math"
	"os"
	"path/filepath"
	"regexp"
	"strconv"
	"strings"
	"testing"
)

// writeTone writes a 44.1 kHz stereo WAV like QEMU's: half a second of
// silence, 3 s of a sine at freq with a silent gap, and silence again.
func writeTone(t *testing.T, freq, gapAt, gapLen float64) string {
	const rate = 44100
	var pcm []byte
	add := func(v float64) {
		s := uint16(int16(v))
		pcm = binary.LittleEndian.AppendUint16(pcm, s)
		pcm = binary.LittleEndian.AppendUint16(pcm, s)
	}
	for i := 0; i < rate/2; i++ {
		add(0)
	}
	for i := 0; i < 3*rate; i++ {
		ts := float64(i) / rate
		if ts >= gapAt && ts < gapAt+gapLen {
			add(0)
			continue
		}
		add(12000 * math.Sin(2*math.Pi*freq*ts))
	}
	for i := 0; i < rate/2; i++ {
		add(0)
	}
	h := []byte("RIFF\x00\x00\x00\x00WAVEfmt \x10\x00\x00\x00\x01\x00\x02\x00")
	h = binary.LittleEndian.AppendUint32(h, rate)
	h = binary.LittleEndian.AppendUint32(h, rate*4)
	h = append(h, 4, 0, 16, 0)
	h = append(h, "data"...)
	h = binary.LittleEndian.AppendUint32(h, uint32(len(pcm)))
	p := filepath.Join(t.TempDir(), "audio.wav")
	if err := os.WriteFile(p, append(h, pcm...), 0o644); err != nil {
		t.Fatal(err)
	}
	return p
}

func measure(t *testing.T, wav string) string {
	g := &gate3{gate: &gate{out: io.Discard}, wav: wav}
	g.measureTone()
	if len(g.results) != 1 {
		t.Fatalf("results: %q", g.results)
	}
	return g.results[0]
}

// An underrun leaves a gap: the tone still measures 440 Hz, and the gap is
// reported rather than read as a lower pitch (Gate 3 saw 427.8 Hz that way).
func TestMeasureToneGap(t *testing.T) {
	r := measure(t, writeTone(t, 440, 0.26, 0.085))
	m := regexp.MustCompile(`recorded ([0-9.]+) Hz`).FindStringSubmatch(r)
	if !strings.HasPrefix(r, "PASS") || m == nil || !strings.Contains(r, "1 gap(s), 85 ms at 0.26 s") {
		t.Fatalf("got %q", r)
	}
	if f, _ := strconv.ParseFloat(m[1], 64); math.Abs(f-440) > 1 {
		t.Errorf("measured %.1f Hz, want 440 within 1 Hz", f)
	}
}

func TestMeasureToneWrongPitch(t *testing.T) {
	if r := measure(t, writeTone(t, 400, 0, 0)); !strings.HasPrefix(r, "FAIL") {
		t.Errorf("got %q", r)
	}
}

// Losing more than a tenth of the tone fails even at the right pitch.
func TestMeasureToneMostlyGaps(t *testing.T) {
	if r := measure(t, writeTone(t, 440, 1, 0.5)); !strings.HasPrefix(r, "FAIL") {
		t.Errorf("got %q", r)
	}
}
