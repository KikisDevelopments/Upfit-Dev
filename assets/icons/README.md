# Upfit · command icons

Open [index.html](index.html) locally. Its two brand marks are reference previews, not toolbar assets. The paired pilot comes first. Each strip runs 16, 20, 24, 48 px on Upfit Dark and Light.

## Design spec · Signal / 24

1. **Geometry.** Primary references: `assets/brand/upfit-studio-icon.svg`, `upfit-sirens-icon.svg` and their `-lockup.svg` counterparts. Use Studio’s upright centre spine and roughly 30° isometric slopes for volume, the U’s soft 45° clipped shoulders for housings, and Sirens’ three spaced rectangular emitters for rhythm. Favour flat runs and bilateral balance; no enclosing app tile.
2. **Weight.** Studio uses 24 units across a 133-high cube in the app mark, 10 across 107 in the lockup (18% vs 9% of centreline height). Use the more open lockup end: one 2-unit outline on an 18-unit nominal span (11%, 1⅓ px at 16). The eight `_alt/` comparisons alone use 2.5, closer to the app mark but prone to closing counters.
3. **Corners.** Round line caps and joins as in both Studio cubes. Straight cuts, or explicit 2/3-unit corner radii; intrinsic circles, lens curves and rotation arcs are not corner fillets. No decorative shadows or gradients.
4. **Grid.** 24 × 24; 3–21 nominal centrelines, half-unit optical overshoot, ink inside 1.5–22.5 (21 square, 1.5 padding; allow 0.25 more ink for the alternate). Whole or half coordinates. Centre on (12,12), balance an arrowhead against its tail, align repeated rails and preserve light between cells. Inspect at 16 first, then 20 and 24.
5. **Accent.** Translate the red/grey/blue bars and split cap into separation, not baked colour. At most one solid focal shape, e.g. an active cell or vertex. All ink `currentColor`; use theme text on panels, accent on selected tools, semantic tints only for status. Shape must carry meaning alone.

## Naming and extension

- `manifest.json` maps stable IDs to title, category, priority, placement (`where`), relative file and `shared-with` IDs. `status: drawn` owns the file. An alias points at the same file and lists its peers; don't duplicate art. A null file is intentional: keep the text, key behaviour or live colour swatch. `alternative` is comparison-only.
- For a new glyph use the action ID with dots replaced by underscores (`tool.move` → `tool_move.svg`); use `panel.<name>` → `panel_<name>.svg` and `addon.<id>` → `addon_<id>.svg`. Use a descriptive namespace for other non-action targets. Add the row to the inventory and manifest, updating all peers when sharing. P1 = daily controls and docks, P2 = other actions, P3 = domain, add-ons, tree and status.
- Hand-draw original geometry. Start with the root attributes of `tool_move.svg`; use only child `path` (absolute commands) and `circle` elements. Keep under 1,500 bytes. No text, external sources, transforms, editor attributes or logos. Numerals and axis strokes are paths. Use recognisable behaviour, not another product's artwork.
- From the repository root run `python assets/icons/check.py --refresh` to rebuild the offline proof from the SVG files, then `python assets/icons/check.py` to verify it (Python 3.10+, standard library). The rebuild reads the two app marks but never writes to `assets/brand/`. Inspect the new mark beside its nearest neighbours on both themes at actual size. Check the counter spaces, weight and centre at 16 before judging the enlarged drawing. Keep raster proof out of Git.

Licence: original work for the Upfit project, same licence as the repository.
