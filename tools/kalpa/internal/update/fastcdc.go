// Package update builds Kalpa's update format (docs/adr/0010-update-format.md):
// content-defined chunks, a chunk store and signed manifests.
//
// The chunker must cut exactly where kalpad's Rust chunker cuts, or clients
// would download chunks they already have. Both follow this definition and
// check tests/update/fastcdc-vectors.json.
package update

import (
	"bufio"
	"io"
)

// Chunk sizes (FastCDC with normalized chunking, level 2).
const (
	MinChunk = 16 << 10
	AvgChunk = 64 << 10
	MaxChunk = 256 << 10
)

// The gear hash shifts left, so its high bits depend on the most bytes:
// test those. 18 bits before the average size (cuts less likely), 14 after
// (more likely), which narrows the size spread around 64 KiB.
const (
	maskSmall uint64 = ((1 << 18) - 1) << (64 - 18)
	maskLarge uint64 = ((1 << 14) - 1) << (64 - 14)
)

// gear is 256 pseudo-random words from SplitMix64 seeded with "kalpa".
var gear = func() (t [256]uint64) {
	s := SplitMix64(0x6b616c7061)
	for i := range t {
		t[i] = s.Next()
	}
	return t
}()

// SplitMix64 is the generator behind the gear table (and the test data).
type SplitMix64 uint64

// Next returns the next value.
func (s *SplitMix64) Next() uint64 {
	*s += 0x9e3779b97f4a7c15
	z := uint64(*s)
	z = (z ^ (z >> 30)) * 0xbf58476d1ce4e5b9
	z = (z ^ (z >> 27)) * 0x94d049bb133111eb
	return z ^ (z >> 31)
}

// Cut returns the length of the next chunk at the start of b, where b holds
// at least MaxChunk bytes or everything that is left.
func Cut(b []byte) int {
	n := len(b)
	if n <= MinChunk {
		return n
	}
	if n > MaxChunk {
		n = MaxChunk
	}
	avg := AvgChunk
	if avg > n {
		avg = n
	}
	var h uint64
	i := MinChunk
	for ; i < avg; i++ {
		h = (h << 1) + gear[b[i]]
		if h&maskSmall == 0 {
			return i + 1
		}
	}
	for ; i < n; i++ {
		h = (h << 1) + gear[b[i]]
		if h&maskLarge == 0 {
			return i + 1
		}
	}
	return n
}

// Chunks calls fn for each chunk of r, in order. The slice is reused.
func Chunks(r io.Reader, fn func([]byte) error) error {
	br := bufio.NewReaderSize(r, 2*MaxChunk)
	buf := make([]byte, 0, 2*MaxChunk)
	eof := false
	for {
		for !eof && len(buf) < MaxChunk {
			n, err := br.Read(buf[len(buf):cap(buf)])
			buf = buf[:len(buf)+n]
			if err == io.EOF {
				eof = true
			} else if err != nil {
				return err
			}
		}
		if len(buf) == 0 {
			return nil
		}
		c := Cut(buf)
		if err := fn(buf[:c]); err != nil {
			return err
		}
		buf = buf[:copy(buf, buf[c:])]
	}
}
