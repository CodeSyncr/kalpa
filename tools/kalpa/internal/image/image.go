// Package image reads image definitions (images/<target>.toml, CLAUDE.md §6.2).
package image

import (
	"fmt"
	"path/filepath"
	"strings"

	"github.com/BurntSushi/toml"
)

// Boot methods.
const (
	BootUEFI     = "uefi-sdboot"     // systemd-boot + a unified kernel image on an ESP
	BootRPi      = "rpi-tryboot"     // Raspberry Pi firmware boot partition
	BootUBoot    = "uboot-bootcount" // RK3588 (Phase 9)
	ProfilePC    = "pc"
	ProfileMicro = "micro"
)

// Image is one image definition.
type Image struct {
	Name   string `toml:"name"`
	Arch   string `toml:"arch"`
	Kernel struct {
		Recipe string   `toml:"recipe"`
		Config []string `toml:"config"`
	} `toml:"kernel"`
	Boot struct {
		Method string `toml:"method"`
	} `toml:"boot"`
	Rootfs struct {
		Format string `toml:"format"`
		Verity bool   `toml:"verity"`
		SizeMB int64  `toml:"size_mb"`
	} `toml:"rootfs"`
	Var struct {
		FS   string `toml:"fs"`
		Grow bool   `toml:"grow"`
	} `toml:"var"`
	Packages []string `toml:"packages"`
	// Definitions of containers (kalpa container), each unpacked into
	// /usr/lib/<its name>.
	Containers []string `toml:"containers"`
	Profile    string   `toml:"profile"`

	File string `toml:"-"`
}

// Load reads and validates an image definition.
func Load(path string) (*Image, error) {
	var im Image
	md, err := toml.DecodeFile(path, &im)
	if err != nil {
		return nil, err
	}
	im.File = path
	var p []string
	for _, k := range md.Undecoded() {
		p = append(p, fmt.Sprintf("unknown key %q", k.String()))
	}
	if im.Name == "" || !strings.HasPrefix(im.Name, "kalpa-") {
		p = append(p, `name must start with "kalpa-"`)
	}
	if im.Arch != "x86_64" && im.Arch != "aarch64" {
		p = append(p, fmt.Sprintf("arch %q is not x86_64 or aarch64", im.Arch))
	}
	if im.Kernel.Recipe == "" {
		p = append(p, "kernel.recipe is required")
	}
	switch im.Boot.Method {
	case BootUEFI, BootRPi:
	case BootUBoot:
		p = append(p, "boot.method uboot-bootcount arrives with the RK3588 image (Phase 9)")
	default:
		p = append(p, fmt.Sprintf("boot.method %q is not uefi-sdboot, rpi-tryboot or uboot-bootcount", im.Boot.Method))
	}
	if im.Rootfs.Format != "erofs" {
		p = append(p, `rootfs.format must be "erofs"`)
	}
	if !im.Rootfs.Verity {
		p = append(p, "rootfs.verity must be true: /usr is always verity-checked (ADR-0011)")
	}
	if im.Rootfs.SizeMB < 256 {
		p = append(p, "rootfs.size_mb must be at least 256")
	}
	if im.Var.FS != "btrfs" {
		p = append(p, `var.fs must be "btrfs"`)
	}
	if len(im.Packages) == 0 {
		p = append(p, "packages is empty")
	}
	switch im.Profile {
	case "pc", "micro", "handheld", "mobile":
	default:
		p = append(p, fmt.Sprintf("profile %q is not pc, micro, handheld or mobile", im.Profile))
	}
	for _, c := range im.Containers {
		if filepath.IsAbs(c) || strings.Contains(c, "..") {
			p = append(p, fmt.Sprintf("container %q must be a repo-relative path", c))
		}
	}
	for _, c := range im.Kernel.Config {
		if filepath.IsAbs(c) || strings.Contains(c, "..") {
			p = append(p, fmt.Sprintf("kernel config %q must be a repo-relative path", c))
		}
	}
	if len(p) > 0 {
		return nil, fmt.Errorf("%s:\n  - %s", path, strings.Join(p, "\n  - "))
	}
	return &im, nil
}
