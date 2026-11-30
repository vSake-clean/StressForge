# StressForge

[Polski](README.md) | **English**

A desktop app (Rust) for checking how much a 3D model can take before it breaks.

## Screenshots

![StressForge](docs/screenshot.png)

## Running

```bash
cargo run --release
```

The compiled program: `target/release/stressforge`.

## How to use

1. **Parts**: load STL/OBJ (button or drag a file onto the window) or add a box/cylinder.
   Set position, rotation, material and print infill. *Shift+drag* moves a part horizontally,
   *Ctrl+drag* vertically, "Drop" lowers the part until it rests on another part or the floor.
2. **Connections**: touching parts can be *glued*, *resting* (compression and friction only)
   or not connected. "Add screw" joins parts with a screw at the clicked spot.
   **Clicking a hole** fits the screw to its center and diameter, and sets the length to the hole depth
   plus 15 mm into the part below. The connection then carries the head pressing on the hole's edge.
3. **Mounting**: "Lying on the floor", "Screwed to the wall" (click the face touching the wall,
   then the screw spots), "Glued to the wall", "Leaning on the wall". The wall and floor are
   indestructible. If the model has screw holes, click the hole (or the wall through it)
   and the screw positions itself. Screw and head diameters can be changed in the list.
4. **Loads**: click the model, set kilograms and direction (like gravity, pressing, pulling, axes).
   You can enable the model's own weight and change the gravity direction.
5. **Test**: "Run strength test" shows at what load the model breaks, and the safety factor.
   A color map shows stress utilization. "Animate until break" increases the load
   to the breaking value, then the model cracks: the crack runs perpendicular to the largest stress,
   and the piece that loses connection to the mount falls off along with fragments.
6. **After the break**: "Continue simulation after break" removes the crack and broken pieces and recomputes the rest,
   until the load drops or the model tears off its mount. You can see whether the model fails catastrophically or still
   holds more after the first crack. "Animate full destruction" replays all stages in order.
7. **Reinforcement**: "Reinforce break spot" adds filament (a layer of set thickness) where the model
   is overloaded and reruns the test right away. "Reinforce until target" repeats this until the model holds
   the target kilograms. Filament avoids the wall, screw holes and load spots. The "Filament" tool
   (brush) adds a patch at the clicked spot. "Undo" removes the last reinforcement, and "Export model
   for printing (STL)" saves the model with the added filament.
   The "Smooth surfaces" toggle smooths the filament and slimmed shape (instead of voxel steps).
8. **Slimming**: "Slim model" removes material step by step where it barely works (from the
   surface, without narrow grooves or closed voids) and reruns the test each time. It stops when the
   model would hold less than the set percentage of strength or the maximum material has been removed. Mounts,
   screw holes and load spots stay untouched. The shape is rebuilt from voxels
   (best with "Precise" accuracy for printing); "Restore shape" undoes the change.
9. **Material comparison**: how much the same model holds in each material from the list (clicking changes the material).

Materials: over 30 entries (PLA, PETG, ABS, ASA, PC, nylons, carbon fiber versions, TPU, PEEK, resins,
aluminium, steels, brass, titanium, wood, MDF) plus "Custom material" with any parameters.
For FDM prints you can set the **layer direction** and inter-layer bond strength - a print pulled
across the layers breaks earlier and along a layer (delamination).

"Save report" saves a test summary to a text file.

View controls: LMB rotates, RMB/MMB pans, wheel zooms, Esc cancels a tool, Delete removes a part.

## How it computes

- The model is split into voxels (hexahedral finite elements with incompatible modes,
  so they handle bending well).
- Contact (resting on the floor, leaning on the wall, parts stacked on each other) works in compression only.
- Solver: conjugate gradients with a multigrid preconditioner.
- Failure criterion: von Mises equivalent stress ≥ material strength; with layers enabled
  also tension across layers ≥ inter-layer strength.

The result is an engineering estimate (linear elasticity). If you don't set print layers, assume a margin of about ×2.

Tests: `cargo test --release` (cantilever beam compared with the analytical result, a hook and its further
cracking, a part stack, print layers, filament reinforcement, slimming, smooth meshes, screw holes).
