# ADR-0016: Fonts from upstream release files

- Status: Accepted
- Date: 2026-11-22

Fonts are data, not programs. Building them from their design sources needs a large Python toolchain
(fontmake, ufo2ft, fontTools, ...) and produces the same files upstream publishes. We take the upstream
release files and pin each by sha256, like every other source:

| Package | Use | Source |
|---|---|---|
| font-inter | interface text | rsms/inter release zip |
| font-jetbrains-mono | terminal and code | JetBrains/JetBrainsMono release zip |
| font-noto-sans | Latin, Greek, Cyrillic fallback | notofonts/latin-greek-cyrillic release |
| font-noto-devanagari | Hindi, Marathi, Sanskrit, Nepali | notofonts/devanagari release |
| font-noto-emoji | colour emoji | googlefonts/noto-emoji release tag |

Variable fonts are installed where upstream ships them; static instances are not duplicated. fontconfig's
defaults in `kalpa-base` prefer Inter, then Noto Sans and Noto Sans Devanagari, then Noto Color Emoji.

This is an exception to "everything from source" (CLAUDE.md) for data files only. A font we change would be
built from source.
