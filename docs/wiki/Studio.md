# Theme Studio, Animation Studio and Island layout

## Preview materials

Open **Settings → Appearance → Theme Studio** and choose **New theme** or open a theme. Under **Finish and shadows**, change opacity, ambient light, noise or gradient angle. Noise adds grain from 0 to 100%. Ambient light needs wallpaper colors. Set a gradient end color to see the angle. Higher contrast removes grain and gradients and makes the surface opaque.

The first Island shows the global draft. Additional samples show displays whose overrides change its appearance. The preview shows the resolved colors and grain. Actual blur and shadows depend on the compositor.

**Apply** saves the global changes together and keeps display overrides. **Undo** restores the previous settings in one step. **Cancel** discards the draft.

## Preview motion

Open **Settings → Motion & timing → Animation Studio**. The graph shows progress over time. **Replay** traces the curve using the current surface change timing and animation speed.

- **Spring** previews damping as you drag. Release the slider to save `animation.damping` and switch the shell to Custom motion. Lower values bounce more. At 100% the spring settles without bouncing. Arrow keys save one percentage point per step.
- **Cubic Bézier** changes Settings page transitions, selection and section resizing until you close Settings. Drag a handle or Tab to X1, Y1, X2 or Y2 and use the arrow keys. Each coordinate ranges from 0 to 1. **Reset curve** restores (0.25, 0.10) and (0.25, 1.00). The shell keeps its saved spring.

With reduced motion enabled, you can still edit the graph. Replay is hidden and Settings transitions snap into place.

## Save and restore presets

Enter a **Preset name** (up to 16 characters) and press Enter or **Save preset**. Reusing a name replaces that preset. Studio keeps up to eight presets in `$XDG_STATE_HOME/kanade/studio.json` (by default `~/.local/state/kanade/studio.json`).

After reopening Settings or restarting Kanade, select a saved name to restore it. A spring applies its damping to the shell as Custom motion. A Bézier curve affects only the current Settings window. **Reset curve** leaves saved presets intact. To remove one, enter its name and choose **Delete preset**.

## Choose what the Island shows

Open **Settings → Island → Island layout**. **Allow satellites** lets other activities appear beside the leader. **One activity** keeps the compact view focused on the leader. Choose **Expand** to expand all persistent activities or limit expansion to media or timers. With either limit, other activities use the automatic layout.

In **Activity priority**, pick preferred content to move it to the front of the list. Drag rows or use Up and Down to adjust the rest. Alerts can still interrupt. Choose **Automatic** to clear the custom order.
