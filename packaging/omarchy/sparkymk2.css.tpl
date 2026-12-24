/* SparkyMK2 in the colours of the current Omarchy theme. Omarchy fills this in on every
   theme switch; install.sh next to this file sets it up (see docs/themes.md). */
:root {
  color-scheme: {{ mode }};

  --bg: {{ background }};
  --bar: {{ mix background foreground 3% }};
  --panel: {{ mix background foreground 5% }};
  --panel-2: {{ mix background foreground 8% }};
  --panel-hover: {{ mix background foreground 12% }};
  --well: {{ dark_background }};
  --well-deep: {{ darker_background }};
  --line: {{ mix background foreground 14% }};
  --line-strong: {{ mix background foreground 22% }};

  --text: {{ foreground }};
  --muted: {{ mix foreground background 35% }};
  --faint: {{ mix foreground background 55% }};

  --accent: {{ accent }};
  --on-accent: {{ background }};
  --teal: {{ cyan }};
  --danger: {{ red }};
  --ok: {{ green }};
}
