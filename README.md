<p align="center">
  <img src="assets/icons/icon_512.png" width="180" alt="Ghostframe icon">
</p>

<h1 align="center">Ghostframe</h1>
<p align="center">See what's hiding in your photos — and wipe it before you share.</p>

## Download
| 🍎 macOS | 🪟 Windows | 🐧 Linux |
|---|---|---|
| [Ghostframe-macos.zip](https://github.com/smowggyayy/ghostframe/releases/latest/download/Ghostframe-macos.zip) | [Ghostframe-windows.zip](https://github.com/smowggyayy/ghostframe/releases/latest/download/Ghostframe-windows.zip) | [ghostframe-linux-x86_64.tar.gz](https://github.com/smowggyayy/ghostframe/releases/latest/download/ghostframe-linux-x86_64.tar.gz) |

Unzip and run — no installer needed. See [all releases](https://github.com/smowggyayy/ghostframe/releases) for older versions.

## What is this?

Every photo you take carries invisible baggage: camera model, timestamps, and often the exact GPS coordinates of where it was taken. Ghostframe lets you see all of that hidden metadata at a glance, flags anything that could give away your location or identity, and strips it out with one click — so the photo looks exactly the same, but tells strangers nothing about you.

## Features

- Works with JPEG, PNG, WebP, HEIC/HEIF (iPhone photos), and TIFF
- Also reads and can strip metadata from videos (MP4, MOV, M4V, 3GP) — see [Video support](#video-support) below, it needs one extra thing installed
- Flags GPS location and other privacy-sensitive fields so they're easy to spot
- Choose to wipe everything, or just the privacy-sensitive stuff — keeping harmless things like color profile intact
- Drop in a whole folder of photos (or videos), not just one at a time
- Shows exactly what got removed from each photo, so you know it actually worked
- Clean up one photo, or a whole batch at once
- Optional update check — off by default, and Ghostframe never talks to the network at all unless you turn it on
- Everything happens locally on your machine — your photos and videos are never uploaded anywhere

## How to use

1. **Open Ghostframe**, then drag a photo or video — or a whole folder of them — into the window, or click **Add Media…**
2. **Look it over.** Anything risky, like GPS location, shows up highlighted so it's easy to spot.
3. Pick a removal mode: **All metadata** wipes everything, **Privacy-sensitive only** keeps the harmless stuff and just strips what could identify you.
4. Click **Remove Metadata** on a single photo, or **Remove Metadata (All)** to clean everything you've loaded at once.
5. Choose where to save the cleaned copy — your original photo is never touched. Ghostframe shows you exactly what was removed.

That's it. The cleaned photo looks identical, just without the hidden info riding along inside it.

## Video support

Ghostframe reads video metadata (GPS, device make/model, timestamps) on its own for **MP4, MOV, M4V, and 3GP** files — no extra setup needed for that part.

**Removing** video metadata needs [ffmpeg](https://ffmpeg.org) installed separately. Ghostframe doesn't bundle it — it's a large piece of software, and most people will never need it, so it's opt-in: install it only if you actually want to strip video metadata, not just view it.

Install it with:

```bash
# macOS (Homebrew)
brew install ffmpeg

# Windows (winget)
winget install ffmpeg

# Linux (Debian/Ubuntu)
sudo apt install ffmpeg
```

Once it's installed, Ghostframe picks it up automatically — no restart or configuration needed, just relaunch the app. Without it, videos are still fully viewable, just view-only; the sidebar shows a 🎬 badge on video entries either way, and hovering over it tells you whether removal is available.

Removal is a lossless remux (no re-encoding, so quality and file size are unaffected) using `ffmpeg -map_metadata -1`. **Privacy-sensitive only** mode clears just the known GPS/make/model/timestamp keys rather than everything — this covers the metadata convention real iPhone-recorded videos use, plus common generic/Android key names, but unlike the photo pipeline it isn't guaranteed exhaustive across every device or editing software's export format. If in doubt, use **All metadata** mode for videos.
