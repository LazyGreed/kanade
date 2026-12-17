# HDR and glass highlights

Kanade adjusts glass edge highlights for the output being drawn. On a mixed desktop, an HDR display can use the adjustment while an SDR display keeps the standard highlight.

Umbriel must report both `enabled` and `hdr_active` as true for the matching output name. Missing or ambiguous names, incomplete state and a disconnected event stream all fall back to the standard highlight.

Translucent Blur panes use the mean brightness of the current output’s wallpaper to adjust the edge. Dark glass against a dark wallpaper gains a brighter lip. Light glass against a light wallpaper gains a darker inner band and a softer highlight. Missing brightness data leaves the standard balance in place.

The bevel simulates refraction by shifting the pane’s gradient or overhead sheen inward near the outline. The shader cannot sample windows or individual wallpaper pixels behind the pane. The compositor supplies the blur. Opaque finishes skip this lighting pass.

HDR highlight adjustment leaves the shell’s buffer format and color space unchanged. An active HDR output alone does not establish that the shell submits HDR buffers.
