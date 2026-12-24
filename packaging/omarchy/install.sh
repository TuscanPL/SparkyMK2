#!/bin/sh
# Make SparkyMK2 follow the Omarchy theme: install the template, point the app's theme file
# at what Omarchy renders from it, and refresh the theme once so the file exists now.
# Run it again at any time; uninstall with --remove.
set -eu

here=$(dirname "$(readlink -f "$0")")
config=${XDG_CONFIG_HOME:-$HOME/.config}
template="$config/omarchy/themed/sparkymk2.css.tpl"
rendered="$HOME/.local/state/omarchy/current/theme/sparkymk2.css"
theme="$config/com.tuscanpl.sparkymk2/theme.css"

if [ "${1:-}" = "--remove" ]; then
  rm -f "$template"
  [ -L "$theme" ] && rm -f "$theme"
  echo "SparkyMK2 is back to its own colours."
  exit 0
fi

if ! command -v omarchy-theme-refresh >/dev/null 2>&1; then
  echo "This is for Omarchy, and omarchy-theme-refresh was not found." >&2
  exit 1
fi
if [ -e "$theme" ] && [ ! -L "$theme" ]; then
  echo "$theme is your own theme file; move it away first." >&2
  exit 1
fi

mkdir -p "$(dirname "$template")" "$(dirname "$theme")"
cp "$here/sparkymk2.css.tpl" "$template"
ln -sfn "$rendered" "$theme"
omarchy-theme-refresh
echo "SparkyMK2 now follows the Omarchy theme."
