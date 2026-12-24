# Themes

SparkyMK2 draws with its own dark colours. To change them, put a CSS file named
`theme.css` in the app's config folder:

| System | Folder |
|---|---|
| Linux | `~/.config/com.tuscanpl.sparkymk2/` |
| Windows | `%APPDATA%\com.tuscanpl.sparkymk2\` |
| macOS | `~/Library/Application Support/com.tuscanpl.sparkymk2/` |

The app reads it at start and checks it every second while it runs, so a change shows
without a restart. Delete the file to go back to the built-in colours. A symlink works too,
which is how a desktop theme can keep the file up to date (see Omarchy below).

![The Samples tab in the built-in colours, in the Omarchy theme Ethereal, and in a light theme](screenshots/themes.png)

## What to put in it

Set any of these on `:root`. Use plain colours (`#7d82d9`, `rgb(…)`) for them, since the
waveform is drawn from their values:

| Variable | What it colours |
|---|---|
| `--bg` | The window |
| `--bar` | The top bar |
| `--panel`, `--panel-2`, `--panel-hover` | Panels, buttons, a button under the pointer |
| `--well`, `--well-deep` | Text fields and lists; the waveform and note lanes |
| `--line`, `--line-strong` | Borders |
| `--text`, `--muted`, `--faint` | Text, from most to least prominent; `--faint` is also the waveform outside Start and End |
| `--accent` | Selection, Start and End, primary buttons |
| `--on-accent` | Text and marks on the accent colour |
| `--teal` | The second pad colour, loop top and fades |
| `--danger`, `--ok` | Errors and deletes; the connected light |

The soft and light shades (`--accent-soft`, `--accent-line`, `--danger-text` and so on) are
mixed from these, so they follow. Set one of them too to override the mix. For a light
theme, add `color-scheme: light;` so scroll bars and form controls match.

```css
:root {
  --bg: #060b1e;
  --panel: #0b1124;
  --text: #ffcead;
  --accent: #7d82d9;
}
```

## Omarchy

On [Omarchy](https://omarchy.org), SparkyMK2 can follow the system theme:

```bash
packaging/omarchy/install.sh
```

It copies `packaging/omarchy/sparkymk2.css.tpl` to `~/.config/omarchy/themed/`, so Omarchy
writes a `sparkymk2.css` for every theme you switch to, and links the app's `theme.css` to
it. The open window changes with the rest of the desktop. `install.sh --remove` undoes it.
