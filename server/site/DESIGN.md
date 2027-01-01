# The page at kalpa.nimbusgo.space

Reading this as: the first page of an operating system in development, for people who will check its claims.
Dial: ENERGY 3 / RHYTHM 3 / MOTION 3

The page is one cutaway drawing. It starts in the sky over the desktop's own wallpaper and goes down through the hill: the desktop, the two copies of the system, the parts, the test records. The roots of Kalpa the tree grow down beside you, and end in the line that the letters of कल्प hang from. The headline says "all the way down", and the page does it.

## The owner's rules

- Swiss editorial layout, with the density of a product tool.
- No Inter, Roboto or Open Sans. One expressive display face and one neutral body face.
- One neutral scale, and one restrained accent used only for primary actions.
- Twelve columns, 80px gutters on a desktop, the hero in columns 2 to 8 and not centred.
- An 8px base; vertical space in multiples of 24px.
- Hairline borders. Section dividers are `1px solid rgba(0, 0, 0, 0.08)`. No shadows, glows or gradients.
- One focal point per screen. No row of three feature cards.
- Animated, and worth playing with. No pictures of Game Mode.

## Why it looks like this

| Choice | Reason |
|---|---|
| Rozha One for headings | A heavy display face drawn in India for Devanagari and Latin together, like the name कल्प |
| Anek Latin for text | Plain and compact, and also from an Indian type family that covers both scripts |
| Pale stone down to near black | The deeper the layer, the darker the ground. It is one neutral scale, a little green |
| Amber | The sun's own colour. Only the main action of a section wears it, and the drawings |
| Colour lives in the drawings | The scene is Kalpa's wallpaper, so the page around it stays quiet |
| A table for what works | People want to look up one part and see where it was tested |

## What moves, and why

| What | Why it is there |
|---|---|
| The sky | It follows the visitor's clock, as Kalpa's wallpaper does. Drag the sun or the moon to try another hour |
| Kalpa the tree | It greets you by the hour, as it does in the shell |
| The roots | They show how far down you are, and lead to the name |
| The dock | The shell's own sums, so it feels the way the real one does |
| The computer | Going back by itself is easier to believe when you can break it |
| The wall of parts | "Built from source" is a claim. This is the list, with a link to each recipe |

Everything runs on one clock (`motion.js`) that stops when nothing moves, and on the shell's spring (`shell/ui/motion.slint`). Under "reduce motion" the page holds still and every control still works. Without scripts it is a plain page with the same words.

## Where the drawings come from

- Hills and the colours of the day: `shell/src/wallpaper.rs`. `sky.js` has the same sums, with the hills a little higher.
- Sun, moon and tree: `shell/ui/characters.slint`. App icons: `shell/ui/appicons.slint`. The dock's swell: `Dock` in `shell/ui/main.slint`.
- The wordmark and icon: the boot logo (`tools/brand/bootlogo.swift`), as outlines.
- The long paths in `index.html` were worked out once from those and pasted in. Edit `index.html` itself.
- The sun's path is in two places that must agree: `arc` in `scene.js`, and `.orb` in `site.css` for the moment before scripts run.
- `card.png` is what links to the page show: the scene at 2 pm, 1200 by 630, without the menu and the text. Take it again if the scene changes.
- The fonts are subsets under the SIL Open Font License (`static/fonts-OFL.txt`).

## Keeping it true

- Every row of the table needs a test record. Change the "Last checked" date with it.
- Say "virtual" until it has run on a real computer.
- The computer has 4,605 pieces a copy because the PC image had that many in `docs/gates/phase2.md`. The three tries, the check, and which copy starts are from there too.
- The list leaves out Anuvad, whose source isn't published. Never link to it.
- After adding or renaming a recipe: `go generate ./site`, in `server/`.

## Before changing it

Look at it at 320, 390, 1024, 1440 and 2560 pixels wide, at noon and at midnight, with the keyboard alone, with reduced motion, and without scripts. Text needs 4.5:1 against what is behind it at every hour: `inkOn` in `sky.js` picks the ink for the sky, and its worst is 4.7:1, just before sunrise.

## The pages at /code

Reading this as: the download page and extension library of a code editor, for developers deciding whether to try it. The owner found
the first version too plain, so this one shows the product.
Dial: ENERGY 3 / RHYTHM 3 / MOTION 1

They are in `server/code/static`. Each choice has its reason:

- **Night blue** (`#0d1014`) is the editor's own background, so its pictures sit on the page without a frame of another colour.
- **Rozha One and Anek Latin** are the faces of Kalpa's page: one family of products.
- **Ketu** is the motif and the only drawing: he sits on the window at the top and sleeps on the footer. He looks at the pointer and
  hops when pressed, for a moment, and then nothing moves. With reduced motion he holds still.
- **Pictures are the real app**, at work on small projects made for them. The debugger's runs off the page because the code to its right
  doesn't matter; the phone gets the Claude panel alone, as a whole window can't be read there.
- **The gold section** is for extensions from VS Code, the question people ask first. It is the only one in that colour.
- **Paper** marks the library, which people come back to and read as a list.
- **Amber** is only on Download and "Open in Kalpa Code".
- No glows, shadows, badges, cards or invented numbers. The one figure (22,000 files in about a second) was measured.

The button offers the download for the visitor's system; without the script it is the Mac's, and all of them are listed below.
What the pages say comes from the signed lists, so they never name something that can't be installed.

## The second design, at /v2 and /v2/code

Reading this as: the same two pages, made calm enough to take in at a glance, for the same people.
Dial: ENERGY 1 / RHYTHM 2 / MOTION 1

The owner asked for pages as clean as zed.dev's. What we took from it is the restraint: one column, one ground, modest headings,
the product first. They wait at /v2, kept out of search engines, until they take the first design's place.
`server/site/static/v2.{html,css,js}` and `server/code/static/v2.html`; one style sheet and one script serve both.

- **One column between two hairlines**, and hairlines between sections, so the page reads as one sheet. No panels, shadows or changes of ground.
- **Paper for Kalpa, night for Kalpa Code**: the first is a light desktop, and the editor's own background is that blue.
- **Rozha One, smaller**: the same voice at 64px and 40px at most.
- **The character stands on the product's picture**: the tree on the desktop, Ketu on the editor. They look at the pointer and hop when pressed.
- **A list that picks the picture** for things you look at, and **cells parted by hairlines** for things you look up.
- **Amber** only on the one main action.
- **The update demo** is the only other thing that moves, and only when asked. Nothing in it that `docs/gates/phase2.md` doesn't show.
- **The desktop's pictures** come from `tools/shell-preview` at 3360 by 2100. They are the shell's own code drawn on a Mac, and the page says
  they hold sample files. Take them again when the look changes.

To put them in place: serve `v2.html` at `/` and `/code`, change the links from `/v2` to `/` and from `/v2/code` to `/code`, drop the
`X-Robots-Tag`, give the new page the old one's `og:` tags, and restyle the extension pages, which still use `code.css`.
