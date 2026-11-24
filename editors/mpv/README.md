# Copy a timestamp from mpv

Pause a local video or audio file at the moment you want to cite. Press **Ctrl+Shift+C** to copy an `rpin:` link, or **Ctrl+Shift+M** to copy a Markdown link. At 12.375 seconds the reference ends in `#t=12.375`. Opening it in mpv returns to that time and pauses.

## Setup

Put [rpin.lua](rpin.lua) in the `scripts` folder of your active mpv configuration and restart mpv. On Windows the usual location is `%APPDATA%\mpv\scripts`. Portable installations use `portable_config\scripts` beside `mpv.exe`. Create the `scripts` folder if needed. You can also try the script from the repository without installing it:

```powershell
mpv --script=.\editors\mpv\rpin.lua "D:\Media\example.mp4"
```

mpv must be able to find `rpin` on `PATH`, and the file must be under a registered storage root. The script sends the local path and playback time to `rpin capture --time … --copy`. Rootpin handles registration, verification, history, and clipboard delivery. mpv displays the result.
