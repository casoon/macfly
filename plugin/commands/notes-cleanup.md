---
description: Audit Apple Notes (empty folders, duplicates, old notes) and propose a cleanup plan
---

Audit my Apple Notes with MacFly and propose a cleanup:

1. Call `notes_overview` and `notes_audit`. Report empty folders, folders with a single note, duplicate folder names, duplicate titles and the oldest notes.
2. Propose concrete steps (move, merge folders, delete empty folders) and ask me which ones to do. Do not touch password-protected notes or anything I did not agree to.
3. After I confirm, call `plan_schema` for the operations you need and create one plan with `plan_create`.
4. Show the preview and tell me to run `macfly plan approve <plan_id>` in my own terminal. Never approve a pending plan yourself.
