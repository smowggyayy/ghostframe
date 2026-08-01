### 🍎 macOS: first launch

Ghostframe isn't notarized by Apple yet, so after unzipping and moving `Ghostframe.app` to `/Applications`, macOS will refuse to open it (or say it's "damaged"). This is just Gatekeeper blocking an unsigned app, not an actual problem with the app.

Fix it once by running this in Terminal:

```
xattr -cr /Applications/Ghostframe.app
```

Then open Ghostframe normally.
