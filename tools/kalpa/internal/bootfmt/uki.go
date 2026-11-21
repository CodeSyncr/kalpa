package bootfmt

import (
	"encoding/binary"
	"errors"
	"fmt"
)

// UKISection is one section added to the systemd-stub.
type UKISection struct {
	Name string // at most 8 bytes, e.g. ".linux"
	Data []byte
}

const (
	scnInitializedData = 0x00000040
	scnMemRead         = 0x40000000
)

// BuildUKI appends sections to a systemd EFI stub and returns the unified
// kernel image. Pass sections in the order systemd's ukify uses: .osrel,
// .cmdline, .uname, .initrd, .linux (the kernel last, as it is largest).
// If the stub's header area has no room for the new section headers, the
// section data is moved down by whole file-alignment units to make room.
func BuildUKI(stub []byte, sections []UKISection) ([]byte, error) {
	if len(stub) < 0x40 || stub[0] != 'M' || stub[1] != 'Z' {
		return nil, errors.New("stub is not a PE file")
	}
	peOff := int(binary.LittleEndian.Uint32(stub[0x3c:]))
	if peOff+24 > len(stub) || string(stub[peOff:peOff+4]) != "PE\x00\x00" {
		return nil, errors.New("stub has no PE signature")
	}
	coff := peOff + 4
	nsec := int(binary.LittleEndian.Uint16(stub[coff+2:]))
	optSize := int(binary.LittleEndian.Uint16(stub[coff+16:]))
	opt := coff + 20
	if binary.LittleEndian.Uint16(stub[opt:]) != 0x20b {
		return nil, errors.New("stub is not PE32+ (64-bit)")
	}
	secAlign := int64(binary.LittleEndian.Uint32(stub[opt+32:]))
	fileAlign := int64(binary.LittleEndian.Uint32(stub[opt+36:]))
	sizeOfHeaders := int64(binary.LittleEndian.Uint32(stub[opt+60:]))
	table := opt + optSize

	secs := make([][]byte, nsec)
	var lastVAEnd, firstVA, firstRaw int64 = 0, 1 << 62, 1 << 62
	var fileEnd int64
	for i := 0; i < nsec; i++ {
		h := append([]byte{}, stub[table+40*i:table+40*(i+1)]...)
		secs[i] = h
		vsize := int64(binary.LittleEndian.Uint32(h[8:]))
		va := int64(binary.LittleEndian.Uint32(h[12:]))
		rawSize := int64(binary.LittleEndian.Uint32(h[16:]))
		raw := int64(binary.LittleEndian.Uint32(h[20:]))
		if va+vsize > lastVAEnd {
			lastVAEnd = va + vsize
		}
		if va < firstVA {
			firstVA = va
		}
		if rawSize > 0 && raw < firstRaw {
			firstRaw = raw
		}
		if raw+rawSize > fileEnd {
			fileEnd = raw + rawSize
		}
	}
	for _, s := range sections {
		if len(s.Name) == 0 || len(s.Name) > 8 {
			return nil, fmt.Errorf("bad section name %q", s.Name)
		}
		for _, h := range secs {
			if string(trimNul(h[0:8])) == s.Name {
				return nil, fmt.Errorf("stub already has a %s section", s.Name)
			}
		}
	}

	// Room for the new headers?
	needEnd := int64(table + 40*(nsec+len(sections)))
	shift := int64(0)
	if needEnd > sizeOfHeaders || needEnd > firstRaw {
		newHeaders := AlignUp(needEnd, fileAlign)
		if newHeaders > firstVA {
			return nil, errors.New("stub has no room for more section headers")
		}
		shift = AlignUp(newHeaders-firstRaw, fileAlign)
		if shift < 0 {
			shift = 0
		}
		sizeOfHeaders = newHeaders
	}

	out := make([]byte, 0, len(stub)+64<<20)
	out = append(out, stub[:table]...)
	// Existing section headers, with raw pointers moved by shift.
	for _, h := range secs {
		if raw := binary.LittleEndian.Uint32(h[20:]); raw != 0 {
			binary.LittleEndian.PutUint32(h[20:], uint32(int64(raw)+shift))
		}
		out = append(out, h...)
	}
	// Placeholders for the new headers; filled once offsets are known.
	newHdrAt := len(out)
	out = append(out, make([]byte, 40*len(sections))...)
	for int64(len(out)) < firstRaw+shift {
		out = append(out, 0)
	}
	out = append(out, stub[firstRaw:fileEnd]...)
	for int64(len(out))%fileAlign != 0 {
		out = append(out, 0)
	}

	va := AlignUp(lastVAEnd, secAlign)
	for i, s := range sections {
		raw := int64(len(out))
		out = append(out, s.Data...)
		for int64(len(out))%fileAlign != 0 {
			out = append(out, 0)
		}
		h := out[newHdrAt+40*i : newHdrAt+40*(i+1)]
		copy(h[0:8], s.Name)
		binary.LittleEndian.PutUint32(h[8:], uint32(len(s.Data)))
		binary.LittleEndian.PutUint32(h[12:], uint32(va))
		binary.LittleEndian.PutUint32(h[16:], uint32(int64(len(out))-raw))
		binary.LittleEndian.PutUint32(h[20:], uint32(raw))
		binary.LittleEndian.PutUint32(h[36:], scnInitializedData|scnMemRead)
		va = AlignUp(va+int64(len(s.Data)), secAlign)
	}

	binary.LittleEndian.PutUint16(out[coff+2:], uint16(nsec+len(sections)))
	binary.LittleEndian.PutUint32(out[coff+4:], 0)          // TimeDateStamp: reproducible
	binary.LittleEndian.PutUint32(out[opt+56:], uint32(va)) // SizeOfImage
	binary.LittleEndian.PutUint32(out[opt+60:], uint32(sizeOfHeaders))
	binary.LittleEndian.PutUint32(out[opt+64:], 0) // CheckSum (not used by UEFI)
	return out, nil
}

func trimNul(b []byte) []byte {
	for i, c := range b {
		if c == 0 {
			return b[:i]
		}
	}
	return b
}
