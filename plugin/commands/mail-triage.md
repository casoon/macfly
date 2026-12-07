---
description: Tidy the Apple Mail inbox — measure, group by sender, propose rules, prepare a plan you approve
argument-hint: "[account, e.g. iCloud]"
---

Help me tidy my Apple Mail inbox with MacFly. Account: $ARGUMENTS (if empty, ask which account after step 1).

Work read-only until I agree on rules, and never claim to have seen the whole inbox without checking it:

1. Call `mail_overview`. Tell me the unread counters per mailbox and the exact mailbox names of the account (archive/junk names differ per account).
2. Call `mail_list` for the inbox with `unread_only`, and raise `scan_limit` until the number of returned mails is close to the unread counter, or say clearly how much you could not see. Group the result by sender domain and show me the top senders with counts.
3. Propose a simple rule per group (archive, keep, leave alone) and ask me. Keep anything ambiguous, such as newsletters I might read.
4. Only after I confirm: call `plan_schema` for `mail_move_batch`, then `plan_create` with one `mail_move_batch` per source→target mailbox, using `local_id` and `subject` exactly as listed.
5. Show me the plan preview and tell me to run `macfly plan approve <plan_id>` in my own terminal. Never approve or apply a plan that is waiting for my approval.

For a recurring setup, point me to `macfly mail rules` (rules, trust, scheduled runs) instead of repeating this by hand.
