# Fullscreen

The Island hides immediately on the output covered by a fullscreen window.
Volume and brightness feedback and surfaces opened by a shortcut can still
appear above that window. They keep their own opening and closing animations.

When fullscreen ends, the hidden Island and any Dock merged into it fade in
together over 150 ms at normal animation speed. Pointer input passes through
until the fade ends. Reduced motion skips the fade. Opening a surface or
entering the overview during the fade restores the Island immediately.
