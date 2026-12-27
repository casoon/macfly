---
title: Workspace hygiene
description: Find old and large files and build artifacts, and clean up through the Trash with an approved plan.
order: 8
---

`macfly hygiene` helps keep Downloads, Desktop and project folders tidy. The
audit only reads; cleaning up is always a plan that moves items to the Trash.
Nothing is deleted, and Finder's **Put Back** restores everything.

```bash
macfly hygiene audit                              # Downloads and Desktop
macfly hygiene audit --older-than-days 180 --min-size-mb 500
macfly hygiene audit --dir ~/GitHub               # a folder you allowed
macfly hygiene audit --format json                # all items, for scripts

macfly hygiene trash ~/Downloads/old.dmg ~/Downloads/archive.zip --label "old installers"
macfly plan approve <plan-id>
```

## What the audit reports

- **Unused:** top-level items not accessed or modified for `--older-than-days`
  (default 90), sorted by size.
- **Large:** items of at least `--min-size-mb` (default 100).
- **Build artifacts:** `node_modules` (next to a `package.json`), Cargo `target`
  (next to a `Cargo.toml`), Swift `.build`, Python virtual environments and
  `__pycache__`, found up to five levels deep. A folder with such a name
  without its project file is not reported.

Hidden items and symlinks are skipped. A folder counts as used when anything
inside it was used, however deep.

## Where it may act

`hygiene.allow_dirs` in the profile lists the folders. The default is
`~/Downloads` and `~/Desktop`. Only items **below** an allowed folder can be
trashed, never the folder itself. `..` or a path that leads out of an allowed
folder is refused when the plan is created and again when it runs. A symlink is
never trashed, neither the link nor its target.
To clean up build artifacts, allow your projects folder:

```json
{
  "profiles": {
    "default": { "hygiene": { "allow_dirs": ["~/Downloads", "~/Desktop", "~/GitHub"] } }
  }
}
```

## Approval

`files_trash` is a high-risk operation: it always needs your approval, in every
[security preset](../plans-and-workflows/#security-presets), and the approval
view lists every path.
