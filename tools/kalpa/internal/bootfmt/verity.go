package bootfmt

import (
	"crypto/sha256"
	"encoding/binary"
	"errors"
	"fmt"
	"io"
	"os"
)

// DPS partition types for the verity data of /usr (ADR-0011).
const (
	TypeUsrVerityX86_64 = "77ff5f63-e7b6-4633-acf4-1565b864c0e6"
	TypeUsrVerityArm64  = "6e11a4e7-fbca-4ded-b9e9-e1a512bb664e"
)

// VerityBlock is the data and hash block size used for /usr.
const VerityBlock = 4096

// Verity describes a dm-verity hash device written by FormatVerity.
type Verity struct {
	RootHash   [32]byte
	Salt       [32]byte
	UUID       [16]byte
	DataBlocks uint64
	HashSize   int64 // bytes written to the hash device, superblock included
}

// FormatVerity reads data (a multiple of 4096 bytes, size bytes long) and
// writes a dm-verity hash device to hash in veritysetup's on-disk format:
// a v1 superblock in the first block, then the hash tree, top level first.
// sha256, hash type 1 (salt prepended), 4 KiB blocks. Same result as
// `veritysetup format --salt=<salt> --uuid=<uuid>`.
func FormatVerity(data io.ReaderAt, size int64, hash io.WriterAt, salt [32]byte, uuid [16]byte) (*Verity, error) {
	if size <= 0 || size%VerityBlock != 0 {
		return nil, fmt.Errorf("verity data size %d is not a positive multiple of %d", size, VerityBlock)
	}
	const perBlock = VerityBlock / sha256.Size // 128 digests per hash block
	blocks := uint64(size / VerityBlock)

	// Level sizes in hash blocks, bottom (over data) first. A single data
	// block needs no tree: its own hash is the root.
	var levels []uint64
	for n := blocks; n > 1; {
		hb := (n + perBlock - 1) / perBlock
		levels = append(levels, hb)
		n = hb
	}
	// On disk, top level first, after the superblock block.
	offsets := make([]int64, len(levels))
	off := int64(VerityBlock)
	for i := len(levels) - 1; i >= 0; i-- {
		offsets[i] = off
		off += int64(levels[i]) * VerityBlock
	}

	digest := func(b []byte) [32]byte {
		h := sha256.New()
		h.Write(salt[:])
		h.Write(b)
		var d [32]byte
		copy(d[:], h.Sum(nil))
		return d
	}
	// hashLevel hashes n blocks read by get into level i.
	hashLevel := func(i int, n uint64, get func(k uint64, buf []byte) error) error {
		in := make([]byte, VerityBlock)
		out := make([]byte, VerityBlock)
		fill := 0
		at := offsets[i]
		for k := uint64(0); k < n; k++ {
			if err := get(k, in); err != nil {
				return err
			}
			d := digest(in)
			copy(out[fill:], d[:])
			fill += sha256.Size
			if fill == VerityBlock || k == n-1 {
				for j := fill; j < VerityBlock; j++ {
					out[j] = 0
				}
				if _, err := hash.WriteAt(out, at); err != nil {
					return err
				}
				at += VerityBlock
				fill = 0
			}
		}
		return nil
	}
	readFrom := func(r io.ReaderAt, base int64) func(uint64, []byte) error {
		return func(k uint64, buf []byte) error {
			_, err := r.ReadAt(buf, base+int64(k)*VerityBlock)
			return err
		}
	}

	hr, ok := hash.(io.ReaderAt)
	if !ok {
		return nil, errors.New("hash device must also be readable")
	}
	top := make([]byte, VerityBlock)
	if len(levels) == 0 {
		if _, err := data.ReadAt(top, 0); err != nil {
			return nil, err
		}
	} else {
		if err := hashLevel(0, blocks, readFrom(data, 0)); err != nil {
			return nil, err
		}
		for i := 1; i < len(levels); i++ {
			if err := hashLevel(i, levels[i-1], readFrom(hr, offsets[i-1])); err != nil {
				return nil, err
			}
		}
		if _, err := hr.ReadAt(top, offsets[len(levels)-1]); err != nil {
			return nil, err
		}
	}
	v := &Verity{RootHash: digest(top), Salt: salt, UUID: uuid, DataBlocks: blocks, HashSize: off}

	// Superblock (struct verity_sb in cryptsetup), padded to one block.
	sb := make([]byte, VerityBlock)
	copy(sb[0:8], "verity\x00\x00")
	binary.LittleEndian.PutUint32(sb[8:], 1)  // version
	binary.LittleEndian.PutUint32(sb[12:], 1) // hash_type
	copy(sb[16:32], uuid[:])
	copy(sb[32:64], "sha256")
	binary.LittleEndian.PutUint32(sb[64:], VerityBlock) // data_block_size
	binary.LittleEndian.PutUint32(sb[68:], VerityBlock) // hash_block_size
	binary.LittleEndian.PutUint64(sb[72:], blocks)      // data_blocks
	binary.LittleEndian.PutUint16(sb[80:], 32)          // salt_size
	copy(sb[88:], salt[:])
	if _, err := hash.WriteAt(sb, 0); err != nil {
		return nil, err
	}
	return v, nil
}

// FormatVerityFile hashes the file at dataPath into a new file at hashPath.
func FormatVerityFile(dataPath, hashPath string, salt [32]byte, uuid [16]byte) (*Verity, error) {
	d, err := os.Open(dataPath)
	if err != nil {
		return nil, err
	}
	defer d.Close()
	fi, err := d.Stat()
	if err != nil {
		return nil, err
	}
	h, err := os.OpenFile(hashPath, os.O_CREATE|os.O_RDWR|os.O_TRUNC, 0o644)
	if err != nil {
		return nil, err
	}
	v, err := FormatVerity(d, fi.Size(), h, salt, uuid)
	if cerr := h.Close(); err == nil {
		err = cerr
	}
	return v, err
}
