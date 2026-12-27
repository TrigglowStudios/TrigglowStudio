#!/bin/sh
# Opens the program, or says which libraries of the system it needs: without them it would close in silence.
here=$(dirname "$(readlink -f "$0")")
missing=$(ldd "$here/trigglow-studio" 2>/dev/null | sed -n 's/^[[:space:]]*\([^ ]*\) => not found.*/\1/p')
if [ -n "$missing" ]; then
  text="Trigglow Studio needs these libraries, which this system doesn't have:

$missing

WebKitGTK 4.1 is libwebkit2gtk-4.1-0 on Debian and Ubuntu, webkit2gtk4.1 on Fedora and webkit2gtk-4.1 on Arch."
  echo "$text" >&2
  zenity --error --title="Trigglow Studio" --text="$text" 2>/dev/null || kdialog --title "Trigglow Studio" --error "$text" 2>/dev/null ||
    xmessage "$text" 2>/dev/null || notify-send "Trigglow Studio" "$text" 2>/dev/null
  exit 1
fi
exec "$here/trigglow-studio" "$@"
