---
'.': minor
---

The developer CLI now records the repository release in `.zunder/state.json`.

**Migration** — Save local edits and run `zunder sync` with the target generator.
On conflict, restore the reported sections from the last successful generation
and retry. Run sync again to confirm it reports `current` with no further changes.
Review and commit the state and generated changes together. No intermediate
generator or manual version edit is needed.
