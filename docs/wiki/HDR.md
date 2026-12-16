# HDR and glass highlights

Kanade adjusts glass edge highlights for the output being drawn. On a mixed desktop, an HDR display can use the adjustment while an SDR display keeps the standard highlight.

Umbriel must report both `enabled` and `hdr_active` as true for the matching output name. Missing or ambiguous names, incomplete state and a disconnected event stream all fall back to the standard highlight.

This adjustment leaves the shell’s buffer format and color space unchanged. An active HDR output alone does not establish that the shell submits HDR buffers.
